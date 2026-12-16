#!/usr/bin/env node
// Runs the plaintext binary from the plaintext-cli-<os>-<cpu> package npm installed for this machine.
const { spawnSync } = require("node:child_process");

// Windows is plaintext-cli-windows-x64: npm refuses the name win32-x64 as spam
const pkg = `plaintext-cli-${process.platform === "win32" ? "windows" : process.platform}-${process.arch}`;
let bin;
try {
  bin = require.resolve(`${pkg}/bin/plaintext${process.platform === "win32" ? ".exe" : ""}`);
} catch {
  console.error(`plaintext: npm didn't install ${pkg}, the package with Plaintext's binary for this machine.`);
  console.error("Binaries exist for macOS, Linux (x64 and arm64) and x64 Windows (on ARM Windows, use x64 Node). If you installed with --omit=optional, install again without it.");
  console.error("More ways to install: https://getplaintext.org/docs/cli/");
  process.exit(1);
}

process.on("SIGINT", () => {}); // Ctrl+C reaches plaintext too: let it exit first, then exit like it did
const r = spawnSync(bin, process.argv.slice(2), { stdio: "inherit" });
if (r.error) {
  console.error(`plaintext: couldn't run ${bin}: ${r.error.message}`);
  process.exit(1);
}
if (r.signal) {
  process.removeAllListeners(r.signal);
  process.kill(process.pid, r.signal);
}
process.exit(r.status ?? 1);
