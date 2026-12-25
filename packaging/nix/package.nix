{
  lib,
  rustPlatform,
  pkg-config,
  libxkbcommon,
  waylandOnly ? false,
}:

let
  cargoToml = lib.importTOML ../../Cargo.toml;
in
rustPlatform.buildRustPackage {
  pname = cargoToml.package.name;
  version = cargoToml.package.version;

  src = lib.cleanSource ../..;

  cargoLock = {
    lockFile = ../../Cargo.lock;
  };

  nativeBuildInputs = [
    pkg-config
  ];

  buildInputs = [
    libxkbcommon
  ];

  buildNoDefaultFeatures = waylandOnly;
  buildFeatures = lib.optionals waylandOnly [ "ui" ];

  # Skip display-server/install integration tests that expect mutable FHS paths.
  checkFlags = [
    "--skip=ui::draw::tests::renderer_loads_a_visible_fixture_font"
    "--skip=ui::draw::tests::host_fallback_renders_cjk_when_a_system_font_is_available"
    "--skip=clean_install_upgrade_and_uninstall_preserve_modified_files"
  ];

  postInstall = ''
    install -Dm644 packaging/local.lilt.Launcher.desktop \
      "$out/share/applications/local.lilt.Launcher.desktop"
    install -d "$out/lib/systemd/user"
    substitute packaging/lilt.service "$out/lib/systemd/user/lilt.service" \
      --replace-fail "ExecStart=%h/.local/bin/lilt-ui --resident" "ExecStart=$out/bin/lilt-ui --resident"
    install -Dm644 packaging/config "$out/share/doc/lilt/config.example"
    install -Dm644 README.md "$out/share/doc/lilt/README.md"
    install -Dm644 LICENSE "$out/share/licenses/lilt/LICENSE"
    install -Dm644 THIRD_PARTY_NOTICES.md "$out/share/licenses/lilt/THIRD_PARTY_NOTICES.md"
  '';

  meta = {
    description = "Lightweight native Rust application launcher for Wayland and X11";
    homepage = "https://github.com/kodejeet/lilt";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "lilt";
  };
}
