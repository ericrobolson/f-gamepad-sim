.PHONY: build build-release run test install

build:
	cargo build

build-release:
	cargo build --release

run:
	cargo run -- $(or $(ARGS),serve)

test:
	cargo watch -x "test"

install: build-release
	install -Dm755 target/release/f-gamepad-sim "$(HOME)/bin/f-gamepad-sim"
