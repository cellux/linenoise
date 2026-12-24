;;; linenoise.el --- Major mode for Linenoise score files -*- lexical-binding: t; -*-

;; Copyright (C) 2026  The Linenoise authors

;; Keywords: languages, music, faces
;; Version: 0.1.0
;; Package-Requires: ((emacs "27.1"))

;;; Commentary:

;; `linenoise-mode' is a self-contained major mode for editing Linenoise
;; `.ln' score files.  It is an editing aid only: its single feature is
;; grammar-based syntax highlighting.  It does not run `lnc', understand the
;; identity of user-defined language objects, or provide completion.
;;
;; Highlighting is logical-line local.  Physical lines joined by an unescaped
;; trailing backslash form one statement, exactly as the parser folds them,
;; but no semantic state is carried across statements.  In particular a word is
;; a command or block word because of its syntactic position on the line, never
;; because it matches a hard-coded list of built-ins or a name from the
;; repository examples.  `osc' and `filter' are highlighted exactly like any
;; other stage word; a user block named `saw' is highlighted exactly like `osc'.
;;
;; The generic Linenoise grammar is implemented directly in this file:
;;
;;   * comments are `#' only at the start of a physical line (after optional
;;     whitespace), so a sharp in a note literal such as `F#4' stays a literal;
;;   * declarations are introduced by a sigil (`~' signal, `&' slot, `%'
;;     pattern block, `@' bus) or by a bare `name:' block header;
;;   * commands are `: [prefix] word ...' with `|' separated stages;
;;   * assignments are `name=value' at any position;
;;   * references are sigil-prefixed (`$' variable, `&' slot, `~' signal,
;;     `%' pattern, `@' bus), tap suffixes (`>name', `>>name'), and feedback
;;     reads (`<name');
;;   * literals are decimal numbers, base-36 sequence values, note/pitch
;;     spellings, typed durations (`b', `s', `ms', `hz'), and decibels (`db').
;;
;; Faces are drawn from the standard font-lock faces so the mode respects any
;; theme; see `linenoise-font-lock-keywords' and the helpers below.

;;; Code:

(require 'subr-x)
(require 'font-lock)
(require 'prog-mode)

(defgroup linenoise nil
  "Major mode for editing Linenoise score files."
  :group 'languages
  :prefix "linenoise-")

;; `font-lock-default-fontify-region' binds these dynamically before running
;; `font-lock-extend-region-functions'; declare them for the byte compiler.
(defvar font-lock-beg)
(defvar font-lock-end)

(defvar linenoise-mode-syntax-table
  (let ((table (make-syntax-table)))
    ;; Linenoise has no string or comment syntax that font-lock should track;
    ;; comments are recognized positionally in `linenoise--comment-ranges'.
    (dolist (char '(?# ?. ?, ?: ?\; ?_ ?- ?+ ?* ?/ ?= ?& ?~ ?% ?@ ?< ?> ?|
                    ?$ ?\\ ?\[ ?\] ?{ ?} ?\( ?\) ?\" ?\'))
      (modify-syntax-entry char "." table))
    table)
  "Syntax table for `linenoise-mode'.")

;;;
;;; Logical lines
;;;

(defun linenoise--continues-p (line)
  "Return non-nil when LINE ends with an unescaped continuation backslash.
Comment lines never continue, matching the parser."
  (and (not (string-match-p "\\`[ \t]*#" line))
       (let* ((trimmed (replace-regexp-in-string "[ \t]+\\'" "" line))
              (count 0)
              (index (1- (length trimmed))))
         (while (and (>= index 0) (eq (aref trimmed index) ?\\))
           (setq count (1+ count)
                 index (1- index)))
         (= (% count 2) 1))))

(defun linenoise--current-line ()
  "Return the text of the physical line at point."
  (buffer-substring-no-properties (line-beginning-position) (line-end-position)))

(defun linenoise--logical-line-start (pos)
  "Return the buffer position at the start of the logical line containing POS."
  (save-excursion
    (goto-char pos)
    (forward-line 0)
    (while (and (> (line-beginning-position) (point-min))
                (save-excursion
                  (forward-line -1)
                  (linenoise--continues-p (linenoise--current-line))))
      (forward-line -1))
    (point)))

(defun linenoise--logical-line-end (pos)
  "Return the buffer position at the end of the logical line containing POS."
  (save-excursion
    (goto-char pos)
    (forward-line 0)
    (let ((end (line-end-position)))
      (while (and (< end (point-max))
                  (linenoise--continues-p (linenoise--current-line)))
        (forward-line 1)
        (setq end (line-end-position)))
      end)))

(defun linenoise--extend-region ()
  "Extend `font-lock-beg'/`font-lock-end' to logical-line boundaries."
  (let ((beg (linenoise--logical-line-start font-lock-beg))
        (end (linenoise--logical-line-end font-lock-end))
        (changed nil))
    (when (< beg font-lock-beg)
      (setq font-lock-beg beg
            changed t))
    (when (> end font-lock-end)
      (setq font-lock-end end
            changed t))
    changed))

;;;
;;; Characters and tokens
;;;

(defun linenoise--digit-p (char)
  "Return non-nil when CHAR is an ASCII decimal digit."
  (and (>= char ?0) (<= char ?9)))

(defun linenoise--ident-char-p (char)
  "Return non-nil when CHAR may appear inside an identifier."
  (or (and (>= char ?a) (<= char ?z))
      (and (>= char ?A) (<= char ?Z))
      (linenoise--digit-p char)
      (eq char ?_)))

(defun linenoise--ident-start-p (char)
  "Return non-nil when CHAR may begin a bare identifier."
  (or (and (>= char ?a) (<= char ?z))
      (and (>= char ?A) (<= char ?Z))
      (eq char ?_)))

(defun linenoise--skip-ws (text start end)
  (let ((index start))
    (while (and (< index end) (memq (aref text index) '(?\s ?\t ?\n)))
      (setq index (1+ index)))
    index))

(defun linenoise--scan-ident (text start end)
  "Scan a dotted identifier in TEXT from START to END.
Return the index one past the identifier, or START when none begins there."
  (let ((index start))
    (while (and (< index end) (linenoise--ident-char-p (aref text index)))
      (setq index (1+ index)))
    (if (= index start)
        start
      (while (and (< index end)
                  (eq (aref text index) ?.)
                  (< (1+ index) end)
                  (linenoise--ident-char-p (aref text (1+ index))))
        (setq index (1+ index))
        (while (and (< index end) (linenoise--ident-char-p (aref text index)))
          (setq index (1+ index))))
      index)))

(defun linenoise--tokens (text &optional start end)
  "Tokenize TEXT between START and END.
Return a list of (BEG . END) index pairs.  Whitespace separates tokens and a
`|' pipe is always a token of its own."
  (let ((index (or start 0))
        (stop (or end (length text)))
        tokens)
    (while (< index stop)
      (cond
       ((memq (aref text index) '(?\s ?\t ?\n))
        (setq index (1+ index)))
       ((eq (aref text index) ?|)
        (push (cons index (1+ index)) tokens)
        (setq index (1+ index)))
       (t
        (let ((token-start index))
          (while (and (< index stop)
                      (not (memq (aref text index) '(?\s ?\t ?\n ?|))))
            (setq index (1+ index)))
          (push (cons token-start index) tokens)))))
    (nreverse tokens)))

;;;
;;; Applying faces
;;;

(defun linenoise--face (_text offsets start end face)
  "Apply FACE to the buffer range covering TEXT indices START..END."
  (when (and offsets (< start end))
    (put-text-property (aref offsets start) (aref offsets end) 'face face)))

;;;
;;; Comments and folded text
;;;

(defun linenoise--comment-ranges (beg end)
  "Return (START . END) buffer ranges of `#' comments in BEG..END."
  (let (ranges)
    (save-excursion
      (goto-char beg)
      (while (and (< (point) end) (not (eobp)))
        (let* ((bol (line-beginning-position))
               (eol (min (line-end-position) end))
               (line (buffer-substring-no-properties bol eol)))
          (when (string-match "\\`[ \t]*#" line)
            (push (cons (+ bol (match-beginning 0)) eol) ranges)))
        (forward-line 1)))
    (nreverse ranges)))

(defun linenoise--in-ranges-p (pos ranges)
  "Return non-nil when POS lies in one of the (START . END) RANGES."
  (let ((inside nil))
    (dolist (range ranges inside)
      (when (and (>= pos (car range)) (< pos (cdr range)))
        (setq inside t)))))

(defun linenoise--folded-text (beg end ranges)
  "Fold BEG..END into a logical line.
Continuation backslashes and commented characters become single spaces.
Return (TEXT . OFFSETS) where OFFSETS maps each TEXT index (and the one-past
end index) to a buffer position."
  (let ((chars nil)
        (offsets (list beg))
        (pos beg))
    (while (< pos end)
      (let ((char (char-after pos)))
        (cond
         ((linenoise--in-ranges-p pos ranges)
          (push ?\s chars)
          (setq pos (1+ pos)))
         ((and (eq char ?\\) (< (1+ pos) end) (eq (char-after (1+ pos)) ?\n))
          (push ?\s chars)
          (setq pos (+ pos 2)))
         (t
          (push char chars)
          (setq pos (1+ pos))))
        (push pos offsets)))
    (cons (apply #'string (nreverse chars))
          (vconcat (nreverse offsets)))))

(defun linenoise--fontify-continuations (beg end)
  "Apply a structural face to continuation backslashes in BEG..END."
  (save-excursion
    (goto-char beg)
    (while (< (point) end)
      (let* ((bol (line-beginning-position))
             (eol (min (line-end-position) end))
             (line (buffer-substring-no-properties bol eol)))
        (when (linenoise--continues-p line)
          (let ((pos eol))
            (while (and (> pos bol) (memq (char-before pos) '(?\s ?\t)))
              (setq pos (1- pos)))
            (when (and (> pos bol) (eq (char-before pos) ?\\))
              (put-text-property (1- pos) pos 'face 'font-lock-keyword-face))))
        (forward-line 1)))))

;;;
;;; Value expressions
;;;

(defun linenoise--match-brace (text from end)
  "Return the index of the `}' closing a `${' in TEXT.
FROM is the index just after `${' and END bounds the scan; return nil when no
matching `}' is found."
  (let ((depth 1)
        (index from)
        (close nil))
    (while (and (< index end) (not close))
      (let ((char (aref text index)))
        (cond
         ((eq char ?{) (setq depth (1+ depth)))
         ((eq char ?})
          (setq depth (1- depth))
          (when (= depth 0)
            (setq close index)))))
      (setq index (1+ index)))
    close))

(defun linenoise--match-bracket (text from end)
  "Return the index of the `]' closing a `[' in TEXT.
FROM is the index just after `[' and END bounds the scan; return nil when no
matching `]' is found."
  (let ((index from)
        (close nil))
    (while (and (< index end) (not close))
      (cond
       ((eq (aref text index) ?\]) (setq close index))
       ((eq (aref text index) ?\[) (setq close nil))  ; nested arrays are invalid
       (t nil))
      (setq index (1+ index)))
    close))

(defun linenoise--top-equals (text start end)
  "Return the first `=' in TEXT START..END that is not inside `${...}'."
  (let ((index start)
        (depth 0)
        (result nil))
    (while (and (< index end) (not result))
      (let ((char (aref text index)))
        (cond
         ((and (eq char ?$) (< (1+ index) end) (eq (aref text (1+ index)) ?{))
          (setq depth (1+ depth)
                index (1+ index)))
         ((eq char ?{) (setq depth (1+ depth)))
         ((eq char ?}) (setq depth (max 0 (1- depth))))
         ((and (eq char ?=) (= depth 0)) (setq result index))))
      (setq index (1+ index)))
    result))

(defun linenoise--match-unit (text index end)
  "Return the length of a duration/decibel/frequency unit in TEXT at INDEX.
END bounds the scan.  Return nil when no unit begins at INDEX."
  (when (< index end)
    (let ((char (downcase (aref text index)))
          (length 0))
      (cond
       ((and (eq char ?m) (< (1+ index) end) (eq (downcase (aref text (1+ index))) ?s))
        (setq length 2))
       ((and (eq char ?d) (< (1+ index) end) (eq (downcase (aref text (1+ index))) ?b))
        (setq length 2))
       ((and (eq char ?h) (< (1+ index) end) (eq (downcase (aref text (1+ index))) ?z))
        (setq length 2))
       ((eq char ?s) (setq length 1))
       ((eq char ?b) (setq length 1)))
      (when (and (> length 0)
                 (or (>= (+ index length) end)
                     (not (linenoise--ident-char-p (aref text (+ index length))))))
        length))))

(defun linenoise--note-end (text start end)
  "Return the index past a note literal at START, or nil."
  (when (< start end)
    (let ((first (upcase (aref text start))))
      (when (and (>= first ?A) (<= first ?G))
        (let ((index (1+ start)))
          (when (and (< index end) (memq (aref text index) '(?# ?b ?B)))
            (setq index (1+ index)))
          (when (and (< index end) (eq (aref text index) ?-))
            (setq index (1+ index)))
          (let ((digits index))
            (while (and (< index end) (linenoise--digit-p (aref text index)))
              (setq index (1+ index)))
            (when (and (> index digits)
                       (or (>= index end)
                           (not (linenoise--ident-char-p (aref text index)))))
              index)))))))

(defun linenoise--fontify-number (text offsets start end)
  "Fontify a numeric/duration/db literal and return the next index."
  (let ((index start))
    (while (and (< index end) (linenoise--digit-p (aref text index)))
      (setq index (1+ index)))
    ;; Decimal fraction.
    (when (and (< index end)
               (eq (aref text index) ?.)
               (< (1+ index) end)
               (linenoise--digit-p (aref text (1+ index))))
      (setq index (1+ index))
      (while (and (< index end) (linenoise--digit-p (aref text index)))
        (setq index (1+ index))))
    ;; Tight duration fraction, `1/4b'.
    (when (and (< index end)
               (eq (aref text index) ?/)
               (< (1+ index) end)
               (linenoise--digit-p (aref text (1+ index))))
      (setq index (1+ index))
      (while (and (< index end) (linenoise--digit-p (aref text index)))
        (setq index (1+ index))))
    (let ((unit (linenoise--match-unit text index end)))
      (when unit
        (setq index (+ index unit))))
    (linenoise--face text offsets start index 'font-lock-constant-face)
    index))

(defun linenoise--fontify-note (text offsets start end)
  "Fontify the note literal in TEXT from START to END and return END."
  (linenoise--face text offsets start end 'font-lock-constant-face)
  end)

(defun linenoise--fontify-identifier (text offsets start end)
  "Fontify the generic identifier in TEXT at START and return the next index."
  (let ((next (linenoise--scan-ident text start end)))
    (linenoise--face text offsets start next 'font-lock-variable-name-face)
    next))

(defun linenoise--fontify-dollar (text offsets start end)
  "Fontify a `$name' or `${binding}' reference and return the next index.
The identifier uses the same face as an assignment or parameter name, so a
variable looks the same where it is bound and where it is read."
  (if (and (< (1+ start) end) (eq (aref text (1+ start)) ?{))
      (let ((close (linenoise--match-brace text (+ start 2) end)))
        (if close
            (progn
              (linenoise--face text offsets start (+ start 2) 'font-lock-keyword-face)
              (linenoise--fontify-binding text offsets (+ start 2) close)
              (linenoise--face text offsets close (1+ close) 'font-lock-keyword-face)
              (1+ close))
          (linenoise--face text offsets start end 'font-lock-variable-name-face)
          end))
    (let ((next (linenoise--scan-ident text (1+ start) end)))
      (if (> next (1+ start))
          (progn
            (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
            (linenoise--face text offsets (1+ start) next 'font-lock-variable-name-face)
            next)
        (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
        (1+ start)))))

(defun linenoise--fontify-binding (text offsets start end)
  "Fontify the contents of `${...}': a name, an optional `=', and a default."
  (let ((equals (linenoise--top-equals text start end)))
    (if equals
        (progn
          (linenoise--face text offsets start equals 'font-lock-variable-name-face)
          (linenoise--face text offsets equals (1+ equals) 'font-lock-negation-char-face)
          (linenoise--fontify-value text offsets (1+ equals) end))
      (linenoise--face text offsets start end 'font-lock-variable-name-face))))

(defun linenoise--fontify-sigil-ref (text offsets start end _sigil)
  "Fontify a SIGIL-prefixed reference such as `&slot', `@bus', or `%pattern'.
The sigil is structural and the identifier uses the declaration-name face, so
a name looks the same where it is declared and where it is referenced."
  (let ((next (linenoise--scan-ident text (1+ start) end)))
    (if (> next (1+ start))
        (progn
          (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
          (linenoise--face text offsets (1+ start) next 'font-lock-function-name-face)
          next)
      (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
      (1+ start))))

(defun linenoise--fontify-tilde (text offsets start end)
  "Fontify a `~signal' reference, including an optional slide target."
  (let ((next (linenoise--scan-ident text (1+ start) end)))
    (if (> next (1+ start))
        (progn
          (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
          (linenoise--face text offsets (1+ start) next 'font-lock-function-name-face)
          (when (and (< next end) (memq (aref text next) '(?< ?>)))
            (linenoise--face text offsets next (1+ next) 'font-lock-keyword-face)
            (linenoise--fontify-value text offsets (1+ next) end)
            (setq next end))
          next)
      (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
      (1+ start))))

(defun linenoise--fontify-greater (text offsets start end)
  "Fontify a tap (`>name', `>>name') or bus routing (`>@bus*EXPR')."
  (let* ((prefix-end (if (and (< (1+ start) end) (eq (aref text (1+ start)) ?>))
                         (+ start 2)
                       (1+ start)))
         (target (linenoise--skip-ws text prefix-end end)))
    (cond
     ;; Bus routing: `>@bus' or `>>@bus' with an optional `*EXPR' gain.
     ((and (< target end) (eq (aref text target) ?@))
      (linenoise--face text offsets start target 'font-lock-keyword-face)
      (linenoise--face text offsets target (1+ target) 'font-lock-keyword-face)
      (let ((name-end (linenoise--scan-ident text (1+ target) end)))
        (linenoise--face text offsets (1+ target) name-end 'font-lock-function-name-face)
        (if (and (< name-end end) (eq (aref text name-end) ?*))
            (progn
              (linenoise--face text offsets name-end (1+ name-end) 'font-lock-negation-char-face)
              (linenoise--fontify-value text offsets (1+ name-end) end)
              end)
          name-end)))
     ;; Tap: `>name' / `>>name'.  A tap is read back as `$name'.
     ((and (< target end) (linenoise--ident-start-p (aref text target)))
      (linenoise--face text offsets start target 'font-lock-keyword-face)
      (let ((name-end (linenoise--scan-ident text target end)))
        (linenoise--face text offsets target name-end 'font-lock-variable-name-face)
        name-end))
     (t
      (linenoise--face text offsets start prefix-end 'font-lock-keyword-face)
      prefix-end))))

(defun linenoise--fontify-less (text offsets start end)
  "Fontify a feedback read `<name', or a bare `<` operator."
  (let ((next (linenoise--scan-ident text (1+ start) end)))
    (if (> next (1+ start))
        (progn
          (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
          (linenoise--face text offsets (1+ start) next 'font-lock-variable-name-face)
          next)
      (linenoise--face text offsets start (1+ start) 'font-lock-negation-char-face)
      (1+ start))))

(defun linenoise--fontify-array (text offsets start end)
  "Fontify a `[ ... ]' array slot value and return the next index."
  (let* ((close (or (linenoise--match-bracket text (1+ start) end)
                    end))
         (index (1+ start)))
    (linenoise--face text offsets start (1+ start) 'font-lock-negation-char-face)
    (while (< index close)
      (let ((char (aref text index)))
        (cond
         ((memq char '(?\s ?\t ?\n)) (setq index (1+ index)))
         ((eq char ?|)
          (linenoise--face text offsets index (1+ index) 'font-lock-keyword-face)
          (setq index (1+ index)))
         (t
          ;; Classify one complete token so a sustain `-' or rest `.' is not
          ;; swallowed by the value scanner.
          (let ((token-end index))
            (while (and (< token-end close)
                        (not (memq (aref text token-end) '(?\s ?\t ?\n ?|))))
              (setq token-end (1+ token-end)))
            (if (member (substring text index token-end) '("-" "."))
                (linenoise--face text offsets index token-end 'font-lock-constant-face)
              (linenoise--fontify-value text offsets index token-end))
            (setq index token-end))))))
    (when (< close end)
      (linenoise--face text offsets close (1+ close) 'font-lock-negation-char-face))
    (if (< close end) (1+ close) end)))

(defun linenoise--fontify-value (text offsets start end)
  "Fontify a value expression between TEXT indices START and END."
  (let ((index start))
    (while (< index end)
      (let ((char (aref text index)))
        (cond
         ((memq char '(?\s ?\t ?\n)) (setq index (1+ index)))
         ((eq char ?$) (setq index (linenoise--fontify-dollar text offsets index end)))
         ((memq char '(?& ?@ ?%))
          (setq index (linenoise--fontify-sigil-ref text offsets index end char)))
         ((eq char ?~) (setq index (linenoise--fontify-tilde text offsets index end)))
         ((eq char ?>) (setq index (linenoise--fontify-greater text offsets index end)))
         ((eq char ?<) (setq index (linenoise--fontify-less text offsets index end)))
         ((eq char ?\[) (setq index (linenoise--fontify-array text offsets index end)))
         ((or (linenoise--digit-p char)
              (and (eq char ?.) (< (1+ index) end)
                   (linenoise--digit-p (aref text (1+ index)))))
          (setq index (linenoise--fontify-number text offsets index end)))
         ((linenoise--note-end text index end)
          (let ((next (linenoise--note-end text index end)))
            (setq index (linenoise--fontify-note text offsets index next))))
         ((linenoise--ident-start-p char)
          (setq index (linenoise--fontify-identifier text offsets index end)))
         (t
          (linenoise--face text offsets index (1+ index) 'font-lock-negation-char-face)
          (setq index (1+ index))))))
    index))

;;;
;;; Line classification
;;;

(defun linenoise--colon-index (text)
  "Return the index of a declaration colon, or nil.
A declaration colon is the first `:' and it precedes any `='."
  (let ((colon (string-match ":" text))
        (equals (string-match "=" text)))
    (when (and colon (or (null equals) (< colon equals)))
      colon)))

(defun linenoise--fontify-param (text offsets start end)
  "Fontify one `NAME=VALUE' parameter between START and END."
  (let ((equals (string-match "=" text start)))
    (if (and equals (< equals end))
        (progn
          (linenoise--face text offsets start equals 'font-lock-variable-name-face)
          (linenoise--face text offsets equals (1+ equals) 'font-lock-negation-char-face)
          (linenoise--fontify-value text offsets (1+ equals) end))
      (linenoise--fontify-value text offsets start end))))

(defun linenoise--fontify-body (text offsets tokens expecting)
  "Fontify a command or block body.
TOKENS is the token list; EXPECTING is non-nil when a stage word is expected."
  (dolist (token tokens)
    (let* ((start (car token))
           (end (cdr token))
           (string (substring text start end))
           (first (aref string 0)))
      (cond
       ((string= string "|")
        (linenoise--face text offsets start end 'font-lock-keyword-face)
        (setq expecting t))
       ((and expecting (string-prefix-p "%" string))
        (linenoise--fontify-value text offsets start end)
        (setq expecting nil))
       ((and expecting (memq first '(?$ ?~ ?< ?@)))
        (linenoise--fontify-value text offsets start end)
        (setq expecting nil))
       ((string-match-p "=" string)
        (linenoise--fontify-param text offsets start end))
       (expecting
        (linenoise--face text offsets start end 'font-lock-builtin-face)
        (setq expecting nil))
       (t
        (linenoise--fontify-value text offsets start end))))))

(defun linenoise--fontify-command (text offsets tokens)
  "Fontify a `: [prefix] ...' command line."
  (let* ((first (car tokens))
         (start (car first))
         (end (cdr first))
         (string (substring text start end)))
    (if (= (length string) 1)
        (linenoise--face text offsets start end 'font-lock-keyword-face)
      (linenoise--face text offsets start (1+ start) 'font-lock-keyword-face)
      (linenoise--face text offsets (1+ start) end 'font-lock-variable-name-face))
    (linenoise--fontify-body text offsets (cdr tokens) t)))

(defun linenoise--fontify-word-line (text offsets tokens)
  "Fontify a block-body word line."
  (let* ((first (car tokens))
         (start (car first))
         (end (cdr first))
         (string (substring text start end))
         (first-char (aref string 0)))
    (if (memq first-char '(?$ ?~ ?< ?@ ?>))
        (progn
          (linenoise--fontify-value text offsets start end)
          (linenoise--fontify-body text offsets (cdr tokens) nil))
      (linenoise--face text offsets start end 'font-lock-builtin-face)
      (linenoise--fontify-body text offsets (cdr tokens) nil))))

(defun linenoise--fontify-slot-value (text offsets start end)
  "Fontify a compact or array sequence-slot value."
  (let ((value (linenoise--skip-ws text start end)))
    (when (< value end)
      (if (eq (aref text value) ?\[)
          (linenoise--fontify-array text offsets value end)
        (let ((index value))
          (while (< index end)
            (let ((char (aref text index)))
              (cond
               ((memq char '(?\s ?\t ?\n)) (setq index (1+ index)))
               ((eq char ?|)
                (linenoise--face text offsets index (1+ index) 'font-lock-keyword-face)
                (setq index (1+ index)))
               ((or (and (>= char ?0) (<= char ?9))
                    (and (>= char ?a) (<= char ?z))
                    (memq char '(?. ?-)))
                (linenoise--face text offsets index (1+ index) 'font-lock-constant-face)
                (setq index (1+ index)))
               (t
                (setq index (linenoise--fontify-value text offsets index end)))))))))))

(defun linenoise--fontify-declaration (text offsets colon)
  "Fontify a `...:' declaration line whose colon is at COLON."
  (let* ((head (substring text 0 colon))
         (sigil (aref head 0))
         (value-start (1+ colon)))
    (cond
     ((eq sigil ?&)
      (linenoise--face text offsets 0 1 'font-lock-keyword-face)
      (linenoise--face text offsets 1 colon 'font-lock-function-name-face)
      (linenoise--face text offsets colon (1+ colon) 'font-lock-keyword-face)
      (linenoise--fontify-slot-value text offsets value-start (length text)))
     ((eq sigil ?~)
      (linenoise--face text offsets 0 1 'font-lock-keyword-face)
      (linenoise--face text offsets 1 colon 'font-lock-function-name-face)
      (linenoise--face text offsets colon (1+ colon) 'font-lock-keyword-face)
      (let* ((value (linenoise--skip-ws text value-start (length text)))
             (tokens (linenoise--tokens text value (length text))))
        (when tokens
          (let ((first (car tokens)))
            (linenoise--face text offsets (car first) (cdr first) 'font-lock-builtin-face)
            (linenoise--fontify-body text offsets (cdr tokens) nil)))))
     ((eq sigil ?%)
      (linenoise--face text offsets 0 1 'font-lock-keyword-face)
      (linenoise--face text offsets 1 colon 'font-lock-function-name-face)
      (linenoise--face text offsets colon (1+ colon) 'font-lock-keyword-face)
      (linenoise--fontify-body
       text offsets (linenoise--tokens text value-start (length text)) nil))
     ((eq sigil ?@)
      (linenoise--face text offsets 0 1 'font-lock-keyword-face)
      (linenoise--face text offsets 1 colon 'font-lock-function-name-face)
      (linenoise--face text offsets colon (1+ colon) 'font-lock-keyword-face)
      (linenoise--fontify-body
       text offsets (linenoise--tokens text value-start (length text)) nil))
     (t
      (linenoise--face text offsets 0 colon 'font-lock-function-name-face)
      (linenoise--face text offsets colon (1+ colon) 'font-lock-keyword-face)
      (linenoise--fontify-body
       text offsets (linenoise--tokens text value-start (length text)) nil)))))

(defun linenoise--fontify-text (text offsets)
  "Classify and fontify the folded logical-line TEXT using OFFSETS."
  (let ((tokens (linenoise--tokens text))
        (trimmed (string-trim text)))
    (unless (string-empty-p trimmed)
      (let* ((first (car tokens))
             (first-string (substring text (car first) (cdr first)))
             (first-char (aref first-string 0))
             (colon (linenoise--colon-index text)))
        (cond
         ;; Standalone selection markers.
         ((member trimmed '("/" "."))
          (linenoise--face text offsets (car first) (cdr first) 'font-lock-keyword-face))
         ;; Commands.
         ((eq first-char ?:) (linenoise--fontify-command text offsets tokens))
         ;; `repeat N'.
         ((string= first-string "repeat")
          (linenoise--face text offsets (car first) (cdr first) 'font-lock-keyword-face)
          (linenoise--fontify-value text offsets (cdr first) (length text)))
         ;; Declaration with a colon before any `='.
         (colon (linenoise--fontify-declaration text offsets colon))
         ;; Signal pushes (`$...', `~...'), feedback reads (`<name'), and
         ;; tap/routing forms (`>name', `>>@bus*EXPR').
         ((memq first-char '(?$ ?~ ?< ?>))
          (linenoise--fontify-value text offsets (car first) (cdr first))
          (linenoise--fontify-body text offsets (cdr tokens) nil))
         ;; Bus reads (`@name').
         ((eq first-char ?@)
          (linenoise--fontify-value text offsets (car first) (cdr first))
          (linenoise--fontify-body text offsets (cdr tokens) nil))
         ;; Assignment/settings lines.
         ((string-match-p "=" first-string)
          (linenoise--fontify-body text offsets tokens nil))
         ;; Block body word lines.
         (t (linenoise--fontify-word-line text offsets tokens)))))))

(defun linenoise--fontify ()
  "Fontify the logical line matched by `match-data'.
This is the single font-lock highlighter; it returns nil so the keyword
machinery does not add a face of its own."
  (save-match-data
    (let* ((beg (match-beginning 0))
           (end (match-end 0))
           (ranges (linenoise--comment-ranges beg end)))
      (dolist (range ranges)
        (put-text-property (car range) (cdr range) 'face 'font-lock-comment-face))
      (linenoise--fontify-continuations beg end)
      (let ((folded (linenoise--folded-text beg end ranges)))
        (linenoise--fontify-text (car folded) (cdr folded)))))
  nil)

;;;
;;; Font-lock setup
;;;

(defun linenoise--font-lock-matcher (limit)
  "Match the next logical line at or before LIMIT.
Blank lines are skipped because they carry no faces."
  (catch 'linenoise--match
    (while (< (point) limit)
      (let ((bol (line-beginning-position))
            (eol (line-end-position)))
        (if (string-match-p "\\`[ \t]*\\'"
                            (buffer-substring-no-properties bol eol))
            (forward-line 1)
          (let ((end (linenoise--logical-line-end bol)))
            (set-match-data (list bol end))
            (goto-char (if (< end (point-max)) (1+ end) end))
            (throw 'linenoise--match t)))))
    nil))

(defvar linenoise-font-lock-keywords
  '((linenoise--font-lock-matcher (0 (linenoise--fontify))))
  "Font-lock keywords for `linenoise-mode'.")

;;;###autoload
(define-derived-mode linenoise-mode prog-mode "Linenoise"
  "Major mode for editing Linenoise `.ln' score files.

This mode provides logical-line-local, grammar-based syntax highlighting.
It does not run scores or understand the identity of user-defined names."
  :group 'linenoise
  :syntax-table linenoise-mode-syntax-table
  (setq-local font-lock-defaults
              '(linenoise-font-lock-keywords
                nil nil nil nil
                (font-lock-multiline . t)))
  (add-hook 'font-lock-extend-region-functions
            #'linenoise--extend-region nil t)
  (setq-local comment-start "#")
  (setq-local comment-end "")
  (setq-local comment-start-skip "[ \t]*#+[ \t]*"))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.ln\\'" . linenoise-mode))

(provide 'linenoise)
;;; linenoise.el ends here
