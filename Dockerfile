# A static musl binary on distroless/static, like the release image: no libc or OpenSSL packages to patch.
FROM rust:1-alpine@sha256:68c96a48cf7f805dc474b7f73379b03b79753d9894bf35d2fbdfa5c59b06e8b0 AS build
WORKDIR /src
COPY . .
# The crates.io downloads and target/ stay in BuildKit cache mounts between builds, so a deploy that
# changes only our code skips compiling the dependencies (and the bundled C code) again; the fat-LTO link
# still optimizes the whole program. `--no-cache` keeps the mounts; `docker builder prune --filter
# type=exec.cachemount` empties them, along with every other build's cache mounts on that machine.
# The hosted server deploys only on pushes that touch server, core, client, docs/app (web.rs embeds it),
# Cargo.toml, Cargo.lock, Dockerfile or .dockerignore. A new path dependency, an include of a file outside
# those, or a new .cargo/ or rust-toolchain file goes into that list in its deploy settings too, or its
# changes never deploy.
RUN --mount=type=cache,id=plaintext-server-cargo,sharing=locked,target=/usr/local/cargo/registry \
    --mount=type=cache,id=plaintext-server-target,sharing=locked,target=/src/target \
    cargo build --locked --release -p plaintext-server && cp target/release/plaintext-server / && mkdir /data

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5
COPY --from=build /plaintext-server /plaintext-server
COPY --from=build --chown=65532:65532 /data /data
ENV PLAINTEXT_DB=/data/plaintext.db PLAINTEXT_ADDR=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/plaintext-server"]
