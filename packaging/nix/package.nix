{
  lib,
  rustPlatform,
  pkg-config,
  patchelf,
  libxkbcommon,
  sqlite,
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
    patchelf
  ];

  # Keep this explicit even without the Nixpkgs cargoUseSystemLibs hook.
  env.LIBSQLITE3_SYS_USE_PKG_CONFIG = "1";
  env.SQLITE3_LIB_DIR = "${lib.getLib sqlite}/lib";
  env.SQLITE3_STATIC = "0";
  preBuild = ''
    pkg-config --atleast-version=3.45.3 sqlite3
  '';
  buildInputs = [
    libxkbcommon
    sqlite
  ];

  buildNoDefaultFeatures = waylandOnly;
  buildFeatures = lib.optionals waylandOnly [ "ui" ];

  # Skip display-server/install/FHS-path tests that assume mutable /usr or /bin tools.
  checkFlags = [
    "--skip=ui::draw::tests::renderer_loads_a_visible_fixture_font"
    "--skip=ui::draw::tests::host_fallback_renders_cjk_when_a_system_font_is_available"
    "--skip=ui::icons::tests::missing_converter_oversized_output_timeout_and_large_svg_are_bounded"
    "--skip=failed_install_reverts_fresh_and_upgraded_files"
    "--skip=offline_dispatcher_uninstall"
    "--skip=dispatcher_updates_only_verified_snapshots_and_keeps_user_data"
    "--skip=installer_migrates_legacy_icons_and_protects_user_files"
    "--skip=old_icon_sizes_are_owned_backed_up_and_restored"
    "--skip=explicit_source_build_does_not_use_an_existing_binary_pair"
    "--skip=niri_shortcut_and_standalone_check_use_the_installed_dispatcher"
    "--skip=installer_service_shutdown_and_explicit_purge"
    "--skip=installer_purge_preflights_links_and_edited_files_before_service_changes"
    "--skip=installer_reports_automatic_fallback_and_rejects_an_invalid_explicit_source"
    "--skip=installer_checks_download_before_extracting_from_pipe_or_reviewed_copy"
    "--skip=clean_install_upgrade_and_uninstall_preserve_modified_files"
    "--skip=custom_prefix_check_dry_run_rollback_and_history_preservation"
    "--skip=optional_xdg_autostart_installs_preserves_modifications_and_removes"
    "--skip=failed_helper_and_stale_entry_are_reported"
    "--skip=terminal_launch_delegates_to_gio_and_reports_missing_terminal_helper"
    "--skip=missing_gio_uses_direct_exec_fallback_and_reports_errors"
  ];

  postInstall = ''
    needed=$(patchelf --print-needed "$out/bin/lilt-ui")
    echo "$needed"
    echo "$needed" | grep -E '(^|/)libsqlite3[.]so[.]0$'
    install -Dm644 packaging/local.lilt.Launcher.desktop \
      "$out/share/applications/local.lilt.Launcher.desktop"
    cp -R packaging/icons "$out/share/"
    install -d "$out/lib/systemd/user"
    substitute packaging/lilt.service "$out/lib/systemd/user/lilt.service" \
      --replace-fail "ExecStart=%h/.local/bin/lilt-ui --resident" "ExecStart=$out/bin/lilt-ui --resident"
    install -Dm644 packaging/config "$out/share/doc/lilt/config.example"
    install -Dm644 packaging/autostart/local.lilt.Launcher.desktop \
      "$out/share/doc/lilt/autostart.desktop.example"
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
