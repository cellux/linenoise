.DEFAULT_GOAL := help

.PHONY: build release help

build:
	cargo build

release:
	cargo build --release

help:
	@echo "Available targets:"
	@echo "  build    Build the project in debug mode"
	@echo "  release  Build the project in release mode"
	@echo "  help     Show this help message"
