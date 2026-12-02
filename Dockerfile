# A static musl binary on distroless/static, like the release image: no libc or OpenSSL packages to patch.
FROM rust:1-alpine@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS build
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p plaintext-server && mkdir /data

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /src/target/release/plaintext-server /plaintext-server
COPY --from=build --chown=65532:65532 /data /data
ENV PLAINTEXT_DB=/data/plaintext.db PLAINTEXT_ADDR=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/plaintext-server"]
