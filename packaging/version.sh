#!/bin/sh
cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.targets[].name == "spotifry") | .version' | head -1
