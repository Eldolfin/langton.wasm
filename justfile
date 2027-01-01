set dotenv-load := true

DEV_PARAMS := "?debug&alpha_retention=255&final_speed=5&number_of_ants=1&speedup_frames=0&start_x=0.5&start_y=0.5"
DEPLOY_DIR := "deploy"
export CARGO_TERM_COLOR := "always"

# Shows this help
help:
    just --list

# Build app with wasm-pack for the web
build-web *args:
    cd crates/app && wasm-pack build --target web --no-typescript {{ args }}

# Build the slim Langton-only embed into crates/embed/pkg (size-first, no debug UI)
build-embed *args: (_build-embed "pkg" args)

# Build the embed with the interactive debug panel (`?debug`) into crates/embed/pkg-debug
build-embed-debug *args: (_build-embed "pkg-debug" "--features debug" args)

_build-embed out *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cd crates/embed
    rm -rf {{ out }}
    # Size profile via `cargo --config` (works with wasm-pack 0.13 and 0.15), own target dir.
    CARGO_TARGET_DIR=../../target/embed wasm-pack build --target web --no-typescript --release \
        --out-dir {{ out }} -- --config size-profile.toml {{ args }}
    # wasm-bindgen glue is not minified; bundle the inline snippet into it and minify.
    esbuild="esbuild"
    command -v esbuild >/dev/null || esbuild="npx --yes esbuild@0.27.2"
    $esbuild {{ out }}/langton_embed.js --bundle --minify --format=esm --log-level=warning \
        --allow-overwrite --outfile={{ out }}/langton_embed.js
    rm -rf {{ out }}/snippets
    wc -c {{ out }}/langton_embed_bg.wasm {{ out }}/langton_embed.js

# Build optimised wasm with debug symbols retained (for profiling)
build-web-profiling:
    cd crates/app && rm -rf pkg && wasm-pack build --target web --no-typescript --profile=release-with-debug --no-opt
    ~/.cache/.wasm-pack/wasm-opt-*/bin/wasm-opt -O -g \
        crates/app/pkg/app_bg.wasm \
        -o crates/app/pkg/app_bg.wasm

# Build app with wasm-pack for the bundlers
build-pkg *args:
    cd crates/app && rm -rf pkg && wasm-pack build --target bundler --scope codeberg {{ args }}

publish-pkg: build-pkg
    cd crates/app/pkg && npm publish --userconfig=../.npmrc

# Run interleaved benchmark comparing current branch vs main
benchmark main_ref="main" duration="5" iterations="2":
    #!/usr/bin/env bash
    set -euo pipefail
    rm -rf /tmp/pr-build /tmp/main-build
    # Build current branch (PR)
    just build-web
    mkdir -p /tmp/pr-build
    cp crates/app/index.html /tmp/pr-build/index.html
    cp -r crates/app/pkg /tmp/pr-build/pkg
    # Build main (handles both old crates/langton and new crates/app layouts)
    current=$(git rev-parse HEAD)
    git stash --include-untracked -q || true
    git checkout "origin/{{ main_ref }}" -q
    # Remove untracked crate dirs left from PR build (workspace glob would choke on them)
    git clean -fdx crates/
    just build-web
    mkdir -p /tmp/main-build
    for crate_dir in crates/app crates/langton; do
        if [ -d "$crate_dir/pkg" ]; then
            cp "$crate_dir/index.html" /tmp/main-build/index.html
            cp -r "$crate_dir/pkg" /tmp/main-build/pkg
            break
        fi
    done
    git checkout "$current" -q
    git stash pop -q 2>/dev/null || true
    # Run interleaved benchmark
    uv run --project tests/ python tests/benchmark_interleaved.py \
        --main-build /tmp/main-build \
        --pr-build /tmp/pr-build \
        --duration "{{ duration }}" \
        --iterations "{{ iterations }}" \
        --main-output main-results.json \
        --pr-output pr-results.json

# Run app and watch for changes
dev:
    #!/bin/sh
    killall live-server entr
    git ls-files | entr -c just build-web --dev &
    live-server --hard --host 127.0.0.1 --open='{{ DEV_PARAMS }}' crates/app &

# Run end-to-end Playwright tests (Python)
test-e2e *args: build-web build-embed build-embed-debug
    uv run --project tests pytest tests/ -n auto -v {{ args }}

# deploy build-web to `pages` branch
deploy: build-web
    #!/bin/sh
    set -xe
    deploy_msg="$(date --iso-8601=seconds)"
    git commit -am "$deploy_msg" || true

    mkdir -p {{ DEPLOY_DIR }}
    cp crates/app/index.html  {{ DEPLOY_DIR }}
    cp crates/app/favicon.png {{ DEPLOY_DIR }}
    cp -r crates/app/pkg      {{ DEPLOY_DIR }}
    rm deploy/pkg/.gitignore
    git switch pages
    git ls-files ':!/.gitignore' -z | xargs -0 rm -f
    mv deploy/* .

    git add .
    git commit --no-verify -m "$deploy_msg"
    git push
    git switch -

# Build and push the builder image (multi-arch, tagged with content hash + latest)
build-push-build-image:
    #!/usr/bin/env bash
    set -euo pipefail
    HASH=$(cat .github/workflows/Dockerfile mise.toml tests/pyproject.toml tests/uv.lock | sha256sum | cut -c1-16)
    IMAGE=codeberg.org/eldolfin/langton.wasm/build-image
    echo "Building $IMAGE:$HASH"
    docker buildx build --platform linux/amd64,linux/arm64 \
        -t "$IMAGE:$HASH" \
        -t "$IMAGE:latest" \
        -f .github/workflows/Dockerfile --push .
    # Update workflow files to reference the new content hash tag
    sed -i "s|build-image:[a-f0-9]\{16\}|build-image:$HASH|g" \
        .github/workflows/ci.yml \
        .github/workflows/benchmark.yml \
        .github/workflows/pages.yml
    echo "Updated workflow files to use $IMAGE:$HASH"

ci:
    cargo fmt --check
    cargo clippy --verbose -- -Dwarnings
    # slim embed alone: debug_ui without its `ui` feature
    cargo clippy --verbose -p langton-embed -- -Dwarnings
    # Unit tests run on the host: .cargo/config.toml defaults to wasm32, whose
    # test binaries cannot be executed. `app` and `debug_ui` are left out of the
    # first run so debug_ui builds without `ui` (headless DebugUI needs no DOM);
    # debug_ui's own tests run separately with its default features.
    cargo test --verbose --target "$(rustc -vV | sed -n 's/^host: //p')" --workspace --exclude app --exclude debug_ui
    cargo test --verbose --target "$(rustc -vV | sed -n 's/^host: //p')" -p debug_ui

fix:
    cargo fmt
    cargo clippy --fix --allow-dirty --allow-staged

# Open remote-pr-opener submit page with hot reload
dev-remote-pr-opener:
    #!/usr/bin/sh
    cd dev/remote-pr-opener
    xdg-open localhost:$PROPENER_PORT/submit &
    export RUST_BACKTRACE=1
    export RUST_LOG=debug
    git ls-files | entr -cr cargo r

# Open remote-pr-opener submit page with docker compose
docker-remote-pr-opener:
    #!/usr/bin/sh
    cd dev/remote-pr-opener
    xdg-open localhost:$PROPENER_PORT/submit &
    export RUST_BACKTRACE=1
    export RUST_LOG=debug
    docker compose up -d --build
