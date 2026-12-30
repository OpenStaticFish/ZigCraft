#!/usr/bin/env bash
# Run from the trusted, pinned unit shell. Do not give proposed code the
# checkout, the runner's home directory, a network or the Docker socket.
set -euo pipefail

work=$(mktemp -d "$RUNNER_TEMP/rust-validation.XXXXXXXX")
tree=$(GIT_INDEX_FILE="$RUNNER_TEMP/opencode-test-index" git write-tree)
path=$(cat "$RUNNER_TEMP/test-path")
crate=$(sed -n 's/^crate=//p' "$RUNNER_TEMP/test-selection")
target=$(basename "$path" .rs)
[[ "$crate" =~ ^[a-z0-9-]+$ && "$target" =~ ^regression_[a-z0-9_]+$ ]]
[[ "$path" == "crates/$crate/tests/$target.rs" ]]

# Resolve everything from the original manifests before unpacking the proposed
# tree. Cargo writes a source replacement config with the absolute vendor path.
sysroot=$(rustc --print sysroot)
vendor="$work/vendor"
cargo vendor --locked --versioned-dirs "$vendor" > "$work/vendor.toml"
mkdir -p "$work/source/target" "$work/layout"
git archive "$tree" | tar -x -C "$work/source"
cmp "$work/source/$path" "$RUNNER_TEMP/proposed-test.rs"

# Use the hosted OS loader and the exact compiler and Nix libraries from the
# unit shell. No image download and no rustup or registry state in the image.
for directory in bin lib lib64; do ln -s "usr/$directory" "$work/layout/$directory"; done
image=$(tar -C "$work/layout" -cf - . | docker import -)
trap 'docker image rm "$image" >/dev/null' EXIT

store_path_list() {
    local entry resolved
    local -a entries directories=()
    IFS=: read -ra entries <<< "$1"
    for entry in "${entries[@]}"; do
        [[ -d "$entry" ]] || continue
        resolved=$(realpath "$entry")
        if [[ "$resolved" == /nix/store/* ]]; then
            directories+=("$resolved")
        fi
    done
    (IFS=:; echo "${directories[*]}")
}

run_isolated() {
    local output
    output=$(mktemp -d "$work/target.XXXXXXXX")
    docker run --rm --user "$(id -u):$(id -g)" --network none --read-only \
        --cap-drop ALL --security-opt no-new-privileges --pids-limit 512 \
        --mount type=bind,src=/nix/store,dst=/nix/store,readonly \
        --mount type=bind,src=/usr,dst=/usr,readonly \
        --mount "type=bind,src=$sysroot,dst=/rust,readonly" \
        --mount "type=bind,src=$vendor,dst=$vendor,readonly" \
        --mount "type=bind,src=$work/vendor.toml,dst=/vendor.toml,readonly" \
        --mount "type=bind,src=$work/source,dst=/project,readonly" \
        --mount "type=bind,src=$output,dst=/project/target" \
        --tmpfs /tmp:rw,nosuid,nodev -w /project \
        -e HOME=/tmp -e CARGO_HOME=/tmp/cargo -e CARGO_NET_OFFLINE=true \
        -e CARGO_TARGET_DIR=/project/target -e CARGO_INCREMENTAL=0 \
        -e CARGO_PROFILE_TEST_DEBUG=0 -e CARGO_PROFILE_DEV_DEBUG=0 \
        -e "PATH=/rust/bin:$(store_path_list "$PATH"):/usr/bin:/bin" \
        -e "LD_LIBRARY_PATH=/rust/lib:$(store_path_list "${LD_LIBRARY_PATH:-}")" \
        -e "PKG_CONFIG_PATH=$(store_path_list "${PKG_CONFIG_PATH:-}")" \
        -e NIX_CFLAGS_COMPILE -e NIX_CFLAGS_LINK -e NIX_LDFLAGS -e RUSTFLAGS \
        "$image" "$@"
}

# Each invocation has its own writable target and temporary filesystem. Do
# not copy untrusted compiler or test output into GitHub's command stream.
run_isolated rustfmt --edition 2024 --check "$path" >/dev/null 2>&1 || {
    echo 'Generated test formatting failed.' >&2; exit 1
}
suite=(cargo --config /vendor.toml test --frozen -j2 --all-features)
if ! run_isolated "${suite[@]}" -p "zc-$crate" --test "$target" -- --test-threads=1 2>&1 |
    awk 'NR == FNR { missing[$0] = 1; count++; next }
         /^test [a-z][a-z0-9_]* \.\.\. ok$/ { delete missing[$2] }
         /^test result: ok\./ && $4 == count && $6 == 0 && $8 == 0 { complete = 1 }
         END { exit (!complete || length(missing) != 0) }' "$RUNNER_TEMP/test-names" -; then
    echo 'Focused Cargo target failed or a proposed test was not run.' >&2
    exit 1
fi
if ! run_isolated "${suite[@]}" --workspace 2>&1 |
    awk 'NR == FNR { missing[$0] = 1; next }
         /^test [a-z][a-z0-9_]* \.\.\. ok$/ { delete missing[$2] }
         END { exit length(missing) != 0 }' "$RUNNER_TEMP/test-names" -; then
    echo 'Full workspace tests failed or a proposed test was not run.' >&2
    exit 1
fi
