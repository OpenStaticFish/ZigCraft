#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
test -x .githooks/pre-push
# Git resolves this path relative to the checkout running the hook. Avoid
# routing another worktree's verification through this one.
git config --local core.hooksPath .githooks
echo "Enabled the local Cargo pre-push checks in .githooks"
