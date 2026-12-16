# plaintext-cli

[Plaintext](https://getplaintext.org) is an open-source password manager with post-quantum end-to-end encryption. This package installs its command line as `plaintext`, which also runs the MCP server that lets AI agents use your logins without seeing them:

```sh
npm install -g plaintext-cli   # then: plaintext signin
npx plaintext-cli --help       # or run it without installing
```

npm picks the binary for your machine from the optional `plaintext-cli-<os>-<cpu>` packages (macOS arm64 and x64, Linux x64 and arm64, Windows x64), so don't install with `--omit=optional`. Each binary is the one from the GitHub release, checked against the release's signed SHA256SUMS before it was packed. Docs and other ways to install: https://getplaintext.org/docs/cli/ and https://github.com/backmeupplz/plaintext.
