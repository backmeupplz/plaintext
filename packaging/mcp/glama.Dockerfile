# Glama's build of the MCP server (glama.ai/mcp/servers/backmeupplz/plaintext, Admin → Dockerfile there; the repo's own
# Dockerfile is the vault server's). It runs the latest release's Linux command line, which, without an agent key, lists
# its tools and answers each call with how to set one up, so Glama can check it with nothing to sign in to.
FROM alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc
RUN wget -qO- https://github.com/backmeupplz/plaintext/releases/latest/download/plaintext-x86_64-unknown-linux-musl.tar.gz \
    | tar -xz -C /usr/local/bin plaintext
ENTRYPOINT ["plaintext", "mcp"]
