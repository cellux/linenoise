;;; linenoise-test.el --- ERT tests for linenoise-mode -*- lexical-binding: t; -*-

;; Copyright (C) 2026  The Linenoise authors

;;; Commentary:

;; Batch-runnable tests for `emacs/linenoise.el'.  They exercise the mode's
;; grammar-based highlighting without needing the Rust compiler or an audio
;; device:
;;
;;   emacs -Q --batch -L emacs -l emacs/linenoise-test.el \
;;         -f ert-run-tests-batch-and-exit

;;; Code:

(add-to-list 'load-path
             (file-name-directory (or load-file-name buffer-file-name)))
(require 'linenoise)
(require 'ert)

(defun linenoise-test--face (source regexp)
  "Fontify SOURCE and return the face at the first match of REGEXP.
Return nil when REGEXP does not match."
  (with-temp-buffer
    (insert source)
    (linenoise-mode)
    (font-lock-ensure)
    (goto-char (point-min))
    (when (re-search-forward regexp nil t)
      (get-text-property (match-beginning 0) 'face))))

;;;
;;; Mode activation
;;;

(ert-deftest linenoise-test-auto-mode-alist ()
  (should (eq (cdr (assoc "\\.ln\\'" auto-mode-alist)) 'linenoise-mode)))

(ert-deftest linenoise-test-auto-mode-selected ()
  (with-temp-buffer
    (setq buffer-file-name "score.ln")
    (set-auto-mode)
    (should (eq major-mode 'linenoise-mode))))

;;;
;;; Comments
;;;

(ert-deftest linenoise-test-mode-derives-from-prog-mode ()
  (with-temp-buffer
    (linenoise-mode)
    (should (derived-mode-p 'prog-mode))
    ;; `#' is punctuation, so syntax-based comment scanning never runs.
    (should (eq (char-syntax ?#) ?.))))

(ert-deftest linenoise-test-comment-at-line-start ()
  (should (eq (linenoise-test--face "# a comment\n" "#")
              'font-lock-comment-face))
  (should (eq (linenoise-test--face "   # indented comment\n" "#")
              'font-lock-comment-face)))

(ert-deftest linenoise-test-sharp-in-note-is-not-a-comment ()
  ;; `F#4' must highlight as a literal; its sharp is not a comment start.
  (should (eq (linenoise-test--face ": osc pitch=F#4 amp=0.2\n" "F#4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=F#4 amp=0.2\n" "#")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=f#4 amp=0.2\n" "f#4")
              'font-lock-constant-face)))

(ert-deftest linenoise-test-comment-does-not-swallow-code ()
  (should (eq (linenoise-test--face "# comment\n: osc\n" "osc")
              'font-lock-builtin-face)))

;;;
;;; Declarations
;;;

(ert-deftest linenoise-test-signal-declaration ()
  (should (eq (linenoise-test--face "~pluck: env attack=8ms\n" "~")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "~pluck: env attack=8ms\n" "pluck")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face "~pluck: env attack=8ms\n" "env")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-slot-declaration ()
  (should (eq (linenoise-test--face "&melody: 0 4 7\n" "&")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "&melody: 0 4 7\n" "melody")
              'font-lock-function-name-face)))

(ert-deftest linenoise-test-pattern-block-declaration-and-call ()
  (should (eq (linenoise-test--face "%trio:\n: %trio\n" "trio")
              'font-lock-function-name-face))
  ;; In a call, `%name' is a reference, not a declaration.
  (should (eq (linenoise-test--face ": %trio bpm=100\n" "trio")
              'font-lock-function-name-face)))

(ert-deftest linenoise-test-block-declaration ()
  (should (eq (linenoise-test--face "bass:\n" "bass")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face "tone_shaper:\n" "tone_shaper")
              'font-lock-function-name-face)))

(ert-deftest linenoise-test-bus-declaration-and-body ()
  (should (eq (linenoise-test--face "@master: tail=0.5s\n" "@")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "@master: tail=0.5s\n" "master")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face "@master: tail=0.5s\n" "tail")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face "@master: tail=0.5s\n" "0.5s")
              'font-lock-constant-face)))

;;;
;;; Commands and block body words
;;;

(ert-deftest linenoise-test-command-and-block-words ()
  (should (eq (linenoise-test--face ": osc pitch=C4\n" "osc")
              'font-lock-builtin-face))
  (should (eq (linenoise-test--face "gain level=0.5\n" "gain")
              'font-lock-builtin-face))
  ;; Position, not identity: an arbitrary name is a command word too.
  (should (eq (linenoise-test--face ": my_thing alpha=1\n" "my_thing")
              'font-lock-builtin-face))
  (should (eq (linenoise-test--face "userword alpha=1\n" "userword")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-command-prefix ()
  (should (eq (linenoise-test--face ":v osc bpm=150\n" "v")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face ":v osc bpm=150\n" "osc")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-parameters-and-assignment-operator ()
  (should (eq (linenoise-test--face ": osc pitch=C4\n" "pitch")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face ": osc pitch=C4\n" "=")
              'font-lock-negation-char-face))
  (should (eq (linenoise-test--face "bpm=120 step=1/2b\n" "bpm")
              'font-lock-variable-name-face)))

;;;
;;; References
;;;

(ert-deftest linenoise-test-sigil-references ()
  ;; The sigil is structural; the identifier uses the name face so it matches
  ;; the declaration.
  (should (eq (linenoise-test--face ": osc pitch=C4+&melody\n" "&")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face ": osc pitch=C4+&melody\n" "melody")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face ": osc amp=~pluck*0.25\n" "pluck")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face "amp=$level\n" "\\$")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "amp=$level\n" "level")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face "@bass\n" "bass")
              'font-lock-function-name-face)))

(ert-deftest linenoise-test-tap-and-feedback-references ()
  ;; Taps are read back as `$name', so their identifiers share the
  ;; variable-name face.
  (should (eq (linenoise-test--face "osc wave=saw >raw\n" "raw")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face "osc wave=saw >>stepped\n" "stepped")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face "<fb\n" "fb")
              'font-lock-variable-name-face)))

(ert-deftest linenoise-test-bus-routing ()
  (should (eq (linenoise-test--face ": kick >>@drums\n" "drums")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face ": pad >@verb*0.4\n" "verb")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face ": pad >@verb*0.4\n" "0.4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face "@master: tail=0s >>@other\n" "other")
              'font-lock-function-name-face)))

(ert-deftest linenoise-test-nested-braced-defaults ()
  (let ((source "amp=${gain=${fallback=0.28}}\n"))
    (should (eq (linenoise-test--face source "gain")
                'font-lock-variable-name-face))
    (should (eq (linenoise-test--face source "fallback")
                'font-lock-variable-name-face))
    (should (eq (linenoise-test--face source "0.28")
                'font-lock-constant-face))))

;;;
;;; Definition/use face consistency
;;;

(ert-deftest linenoise-test-names-keep-their-face-when-used ()
  "A name looks the same where it is declared and where it is referenced."
  ;; A signal name.
  (should (eq (linenoise-test--face "~env: env attack=1ms\n" "env")
              (linenoise-test--face ": osc amp=~env\n" "env")))
  ;; A slot name.
  (should (eq (linenoise-test--face "&melody: 0 4 7\n" "melody")
              (linenoise-test--face ": osc pitch=C4+&melody\n" "melody")))
  ;; A pattern block name.
  (should (eq (linenoise-test--face "%trio:\n" "trio")
              (linenoise-test--face ": %trio\n" "trio")))
  ;; A bus name.
  (should (eq (linenoise-test--face "@drums:\n" "drums")
              (linenoise-test--face ": kick >>@drums\n" "drums")))
  ;; NOTE: a stack-block declaration is deliberately *not* compared with its
  ;; invocation.  `: bass' and `: osc' occupy the same stage-word position and
  ;; cannot be told apart without a name table, so block declarations use the
  ;; declaration face while stage words use the command face.
  ;; A variable and its `$' reference.
  (should (eq (linenoise-test--face "x=1\n" "x")
              (linenoise-test--face "y=$x\n" "x")))
  ;; A tap created by `>name' and read back as `$name'.
  (should (eq (linenoise-test--face "osc wave=saw >raw\n" "raw")
              (linenoise-test--face "amp=$raw\n" "raw"))))

;;;
;;; Literals
;;;

(ert-deftest linenoise-test-numeric-and-duration-literals ()
  (should (eq (linenoise-test--face ": osc dur=0.45b\n" "0.45b")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc dur=1/4b\n" "1/4b")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc dur=250ms\n" "250ms")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc amp=-6db\n" "6db")
              'font-lock-constant-face)))

(ert-deftest linenoise-test-note-literals ()
  (should (eq (linenoise-test--face ": osc pitch=C4\n" "C4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=C-4\n" "C-4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=Db4\n" "Db4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=C#4\n" "C#4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face ": osc pitch=C3,Eb3,G3\n" "Eb3")
              'font-lock-constant-face)))

(ert-deftest linenoise-test-slots-and-barlines ()
  (should (eq (linenoise-test--face "&melody: 0 4 7 b\n" "4")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face "&melody: 0 4 | 7 4\n" "|")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "&vmel: 037ac||\n" "||")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "&melody: 0 . 7\n" "\\.")
              'font-lock-constant-face)))

(ert-deftest linenoise-test-array-slots ()
  (should (eq (linenoise-test--face "&len: [1/4b 1/2b 1b]\n" "1/2b")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face "&notes: [C3 . E3,G3 -]\n" "E3")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face "&notes: [C3 . E3,G3 -]\n" "-")
              'font-lock-constant-face))
  (should (eq (linenoise-test--face "&notes: [C3 . E3,G3 -]\n" "\\[")
              'font-lock-negation-char-face)))

;;;
;;; Structural markers and operators
;;;

(ert-deftest linenoise-test-structural-markers ()
  (should (eq (linenoise-test--face "/\n" "/")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face ".\n" "\\.")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "repeat 4\n" "repeat")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face "repeat 4\n" "4")
              'font-lock-constant-face)))

(ert-deftest linenoise-test-expression-operators ()
  (should (eq (linenoise-test--face ": osc pitch=C4+12\n" "\\+")
              'font-lock-negation-char-face))
  (should (eq (linenoise-test--face ": osc amp=(1+2)/4b\n" "(")
              'font-lock-negation-char-face)))

;;;
;;; Pipelines
;;;

(ert-deftest linenoise-test-pipeline-punctuation ()
  (should (eq (linenoise-test--face ": osc wave=saw | filter | gain\n" "|")
              'font-lock-keyword-face))
  (should (eq (linenoise-test--face ": osc wave=saw | filter | gain\n" "filter")
              'font-lock-builtin-face))
  (should (eq (linenoise-test--face ": osc wave=saw | filter | gain\n" "gain")
              'font-lock-builtin-face))
  ;; The same pipeline rules apply to block-body lines.
  (should (eq (linenoise-test--face "osc wave=saw | filter | gain\n" "filter")
              'font-lock-builtin-face))
  (should (eq (linenoise-test--face "~unit | gain level=&phase\n" "gain")
              'font-lock-builtin-face)))

;;;
;;; Continuations
;;;

(ert-deftest linenoise-test-continuation-joins-logical-lines ()
  (let ((source ": osc degree=&melody \\\n       root=F4 \\\n       dur=0.45b\n"))
    (should (eq (linenoise-test--face source "melody")
                'font-lock-function-name-face))
    (should (eq (linenoise-test--face source "root")
                'font-lock-variable-name-face))
    (should (eq (linenoise-test--face source "F4")
                'font-lock-constant-face))
    (should (eq (linenoise-test--face source "\\\\\n")
                'font-lock-keyword-face))))

(ert-deftest linenoise-test-continuation-affects-classification ()
  ;; Joining matters: `filter' after a continued `|' is a stage word, which it
  ;; would not be if the second physical line were parsed on its own.
  (should (eq (linenoise-test--face ": osc wave=saw \\\n       | filter\n" "filter")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-escaped-backslash-does-not-continue ()
  ;; `\\' at end of line is an escaped backslash, not a continuation, so the
  ;; next physical line is a separate statement.
  (should (eq (linenoise-test--face ": osc a=1\\\\\nfilter type=lp12\n" "filter")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-extend-region-refontifies-logical-line ()
  ;; Fontify only the second physical line; the region extension must include
  ;; the whole continued command so its first line is classified correctly.
  (with-temp-buffer
    (insert ": osc \\\n       pitch=C4\n")
    (linenoise-mode)
    (let ((beg (save-excursion
                 (goto-char (point-min))
                 (forward-line 1)
                 (point))))
      (font-lock-ensure beg (point-max)))
    (goto-char (point-min))
    (should (re-search-forward "osc" nil t))
    (should (eq (get-text-property (match-beginning 0) 'face)
                'font-lock-builtin-face))))

;;;
;;; Generic identifiers and the absence of a name table
;;;

(ert-deftest linenoise-test-block-name-differs-from-stage-word ()
  ;; `pluck:' is a declaration and `osc' a stage word, so they get different
  ;; faces even though both are identifiers.
  (should (eq (linenoise-test--face "pluck:\nosc freq=440\n" "pluck")
              'font-lock-function-name-face))
  (should (eq (linenoise-test--face "pluck:\nosc freq=440\n" "osc")
              'font-lock-builtin-face)))

(ert-deftest linenoise-test-values-are-generic-identifiers ()
  ;; Values such as `saw' or `lp24' have no dedicated role; they fall back to
  ;; the generic identifier face.
  (should (eq (linenoise-test--face ": osc wave=saw\n" "saw")
              'font-lock-variable-name-face))
  (should (eq (linenoise-test--face ": filter type=lp24\n" "lp24")
              'font-lock-variable-name-face)))

(ert-deftest linenoise-test-builtins-are-not-special-cased ()
  ;; `osc' and `filter' are highlighted exactly like an unknown stage word in
  ;; the same position, so the mode needs no DSP name table.
  (should (eq (linenoise-test--face ": osc a=1\n" "osc")
              (linenoise-test--face ": zzz a=1\n" "zzz")))
  (should (eq (linenoise-test--face ": osc | filter | gain\n" "filter")
              (linenoise-test--face ": osc | zzz | gain\n" "zzz"))))

(provide 'linenoise-test)
;;; linenoise-test.el ends here
