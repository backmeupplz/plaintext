{
  lib,
  stdenv,
  rustPlatform,
  fetchFromGitHub,
  pkg-config,
  udev,
  sqlite,
  versionCheckHook,
  nix-update-script,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "plaintext";
  version = "0.1.8";

  src = fetchFromGitHub {
    owner = "backmeupplz";
    repo = "plaintext";
    tag = "v${finalAttrs.version}";
    hash = "sha256-jLXwwZtRiwYRfn4Hhm3Ws5Uy+gbh7EydG/7vqeTjtH4=";
  };

  cargoHash = "sha256-cb71t9SURoWYnw4UPkqnAPjzIBRq+6SBV3E6JtGHGmM=";

  cargoBuildFlags = [ "--package=plaintext-cli" ];
  cargoTestFlags = [ "--package=plaintext-cli" ];

  # Security keys go through hidapi, which needs libudev on Linux.
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ pkg-config ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ udev ];
  # The tests run a server, and their build links the system SQLite.
  checkInputs = [ sqlite ];
  # The tests talk to that server on 127.0.0.1.
  __darwinAllowLocalNetworking = true;

  nativeInstallCheckInputs = [ versionCheckHook ];
  doInstallCheck = true;

  passthru.updateScript = nix-update-script { };

  meta = {
    description = "Post-quantum, end-to-end encrypted password manager: command line and MCP server";
    homepage = "https://getplaintext.org";
    changelog = "https://github.com/backmeupplz/plaintext/releases/tag/v${finalAttrs.version}";
    license = lib.licenses.mit;
    maintainers = with lib.maintainers; [ backmeupplz ];
    mainProgram = "plaintext";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
})
