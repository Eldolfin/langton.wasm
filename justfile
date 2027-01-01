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
    # Worker files: each one is self-contained next to the glue (`start-worker.js` and the
    # debug entry only load `langton_embed.js` lazily / by reference, so it is not copied in).
    cp worker/*.js {{ out }}/
    if [ "{{ out }}" = pkg ]; then workers=worker entries=start-worker; else workers=panel-worker entries=debug; fi
    for f in $workers; do
        # No `import.meta.url` in there, or bundlers would emit the WASM once more for the worker.
        $esbuild {{ out }}/$f.js --bundle --minify --format=esm --log-level=warning \
            --define:import.meta.url=self.location.href --outfile={{ out }}/$f.out
    done
    for f in $entries; do
        $esbuild {{ out }}/$f.js --bundle --minify --format=esm --log-level=warning \
            --external:./langton_embed.js --outfile={{ out }}/$f.out
    done
    for f in $(cd worker && ls *.js); do rm {{ out }}/$f; done
    for f in $workers $entries; do mv {{ out }}/$f.out {{ out }}/$f.js; done
    (cd {{ out }} && wc -c *.wasm *.js)

# Build the 3D relief renderer (WebGL2, loaded on demand by a host) into crates/relief/pkg
build-relief *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cd crates/relief
    rm -rf pkg
    # Same size profile and target dir as the slim embed (see `_build-embed`).
    CARGO_TARGET_DIR=../../target/embed wasm-pack build --target web --no-typescript --release \
        -- --config ../embed/size-profile.toml {{ args }}
    esbuild="esbuild"
    command -v esbuild >/dev/null || esbuild="npx --yes esbuild@0.27.2"
    # wasm-bindgen lists the inline snippet once per function the WASM imports as is: same module, harmless.
    $esbuild pkg/langton_relief.js --bundle --minify --format=esm --log-level=warning \
        --log-override:duplicate-object-key=silent --allow-overwrite --outfile=pkg/langton_relief.js
    rm -rf pkg/snippets
    wc -c pkg/langton_relief_bg.wasm pkg/langton_relief.js

# Build optimised wasm with debug symbols retained (for profiling)
build-web-profiling:
    cd crates/app && rm -rf pkg && wasm-pack build --target web --no-typescript --profile=release-with-debug --no-opt
    ~/.cache/.wasm-pack/wasm-opt-*/bin/wasm-opt -O -g \
        crates/app/pkg/app_bg.wasm \
        -o crates/app/pkg/app_bg.wasm

# Build the npm package @codeberg/langton into target/pkg: `.` = slim embed, `./debug` = embed with the debug panel
build-pkg: build-embed build-embed-debug
    #!/usr/bin/env bash
    set -euo pipefail
    out="$PWD/target/pkg"
    rm -rf "$out"
    mkdir -p "$out"
    esbuild="esbuild"
    command -v esbuild >/dev/null || esbuild="npx --yes esbuild@0.27.2"
    for entry in "slim:" "debug:--features debug"; do
        name="${entry%%:*}"
        features="${entry#*:}"
        tmp="$PWD/target/pkg-$name"
        rm -rf "$tmp"
        (cd crates/embed && CARGO_TARGET_DIR=../../target/embed wasm-pack build --target bundler --no-typescript \
            --release --out-dir "$tmp" -- --config size-profile.toml $features)
        # The wasm imports `./langton_embed_bg.js` and the inline-JS snippets by path, so the files keep their
        # names and places: minify each one in place (no bundling, so the snippets stay single instances).
        mkdir -p "$out/$name"
        cp -r "$tmp/snippets" "$out/$name/snippets"
        cp "$tmp/langton_embed_bg.js" "$tmp/langton_embed.js" "$tmp/langton_embed_bg.wasm" "$out/$name/"
        $esbuild "$out/$name/langton_embed_bg.js" "$out/$name"/snippets/*/inline*.js --minify --format=esm \
            --log-level=warning --allow-overwrite --outdir="$out/$name" --outbase="$out/$name"
        cp "crates/embed/npm/$name.d.ts" "$out/$name/langton_embed.d.ts"
        [ "$name" = debug ] || cp crates/embed/npm/start-worker.d.ts "$out/$name/"
        # The worker files come from the web build and load this build's WASM, so it must be the same.
        web=crates/embed/pkg; [ "$name" = debug ] && web=crates/embed/pkg-debug
        cmp "$web/langton_embed_bg.wasm" "$out/$name/langton_embed_bg.wasm"
        (cd "$web" && cp $(ls *.js | grep -v '^langton_embed.js$') "$out/$name/")
        rm -rf "$tmp"
    done
    # `./relief`: the 3D relief renderer, a separate WASM that a host loads on demand.
    tmp="$PWD/target/pkg-relief"
    rm -rf "$tmp"
    (cd crates/relief && CARGO_TARGET_DIR=../../target/embed wasm-pack build --target bundler --no-typescript \
        --release --out-dir "$tmp" -- --config ../embed/size-profile.toml)
    mkdir -p "$out/relief"
    cp -r "$tmp/snippets" "$out/relief/snippets"
    cp "$tmp/langton_relief_bg.js" "$tmp/langton_relief.js" "$tmp/langton_relief_bg.wasm" "$out/relief/"
    $esbuild "$out/relief/langton_relief_bg.js" "$out/relief"/snippets/*/inline*.js --minify --format=esm \
        --log-level=warning --allow-overwrite --outdir="$out/relief" --outbase="$out/relief"
    cp crates/embed/npm/relief.d.ts "$out/relief/langton_relief.d.ts"
    rm -rf "$tmp"
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/langton/Cargo.toml | head -1)"
    sed "s/@VERSION@/$version/" crates/embed/npm/package.json > "$out/package.json"
    cp README.md LICENSE CHANGELOG.md "$out/"
    (cd "$out" && find . -type f | sort | xargs wc -c)

# Publish target/pkg to the Codeberg npm registry (needs CODEBERG_REGISTRY_TOKEN, see crates/langton/.npmrc)
publish-pkg: build-pkg
    cd target/pkg && npm publish --userconfig=../../crates/langton/.npmrc

# Run interleaved benchmark comparing current branch vs main.
# Builds PR and main in parallel (separate worktree + target dir), then measures.
# Defaults: 1.5s per sample, 5 iterations (~2min of measurement for 6 scenarios).
benchmark main_ref="main" duration="1.5" iterations="5":
    #!/usr/bin/env bash
    set -euo pipefail
    rm -rf /tmp/pr-build /tmp/main-build /tmp/main-src
    git worktree prune
    git worktree add --detach -f /tmp/main-src "origin/{{ main_ref }}" -q
    # Build PR and main concurrently (no measurement happens during builds)
    just build-web &
    pr_pid=$!
    (cd /tmp/main-src && CARGO_TARGET_DIR="$PWD/../main-target" just build-web) &
    main_pid=$!
    wait $pr_pid
    wait $main_pid
    mkdir -p /tmp/pr-build /tmp/main-build
    cp crates/app/index.html /tmp/pr-build/index.html
    cp -r crates/app/pkg /tmp/pr-build/pkg
    # Handles both old crates/langton and new crates/app layouts
    for crate_dir in /tmp/main-src/crates/app /tmp/main-src/crates/langton; do
        if [ -d "$crate_dir/pkg" ]; then
            cp "$crate_dir/index.html" /tmp/main-build/index.html
            cp -r "$crate_dir/pkg" /tmp/main-build/pkg
            break
        fi
    done
    git worktree remove --force /tmp/main-src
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
test-e2e *args: build-web build-embed build-embed-debug build-relief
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
