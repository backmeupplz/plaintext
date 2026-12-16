# A static musl binary on distroless/static, like the release image: no libc or OpenSSL packages to patch.
FROM rust:1-alpine@sha256:2f8c15e04967a212aa08ed42123f793030e0db65b3d5da840b54cc48ef4bd51b AS build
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

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /plaintext-server /plaintext-server
COPY --from=build --chown=65532:65532 /data /data
ENV PLAINTEXT_DB=/data/plaintext.db PLAINTEXT_ADDR=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/plaintext-server"]
