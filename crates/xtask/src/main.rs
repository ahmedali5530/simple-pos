//! Repository tasks. Run through the `xtask` alias: `cargo xtask plugins <command>`.
//!
//! The plugin commands keep static linking from leaking into the core: a plugin is a directory,
//! `install` wires it into the workspace and regenerates the composition root, and `remove`
//! unwires it without deleting the shop's data.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use toml_edit::{DocumentMut, Item, Value};

fn main() {
    if let Err(error) = cli() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn cli() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((group, rest)) if group == "plugins" => plugins(rest),
        _ => {
            print_help();
            Ok(())
        }
    }
}

fn plugins(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        print_help();
        return Ok(());
    };
    match command.as_str() {
        "sync" => sync(),
        "check" => check(),
        "list" => list(),
        "install" => install(rest),
        "install-decl" => install_decl(rest),
        "install-wasm" => install_wasm(rest),
        "remove" => remove(rest),
        "remove-decl" => remove_decl(rest),
        "remove-wasm" => remove_wasm(rest),
        "new" => scaffold(rest),
        "package" => package_cmd(rest),
        "gen-key" => gen_key(rest),
        "sign" => sign_pkg(rest),
        "verify" => verify_pkg(rest),
        "build-guest" => build_guest(rest),
        other => bail!("unknown command `plugins {other}`; run `cargo xtask` for help"),
    }
}

fn build_guest(args: &[String]) -> Result<()> {
    let name = args.first().map(String::as_str).unwrap_or("adjust-bill-gift");
    let guest_dir = root().join("crates/guests").join(name);
    if !guest_dir.join("Cargo.toml").is_file() {
        bail!("guest crate not found at {}", guest_dir.display());
    }
    let status = Command::new("cargo")
        .args([
            "build",
            "--target",
            "wasm32-unknown-unknown",
            "--release",
            "--manifest-path",
        ])
        .arg(guest_dir.join("Cargo.toml"))
        .current_dir(root())
        .status()
        .context("cargo build guest")?;
    if !status.success() {
        bail!("guest build failed");
    }
    let crate_name = name.replace('-', "_");
    let module_path = guest_dir
        .join("target/wasm32-unknown-unknown/release")
        .join(format!("{crate_name}.wasm"));
    if !module_path.is_file() {
        bail!("missing guest wasm at {}", module_path.display());
    }
    let module = fs::read(&module_path)?;
    let component = wit_component::ComponentEncoder::default()
        .module(&module)
        .context("wit-component module")?
        .encode()
        .context("wit-component encode")?;
    let out = match name {
        "adjust-bill-gift" => root().join("fixtures/wasm-gift/plugin.wasm"),
        other => root()
            .join("fixtures")
            .join(other)
            .join("plugin.wasm"),
    };
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&out, &component)?;
    println!(
        "Built component guest `{name}` → {} ({} bytes)",
        out.display(),
        component.len()
    );
    Ok(())
}

fn gen_key(args: &[String]) -> Result<()> {
    let out = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("fixtures/signing"));
    fs::create_dir_all(&out)?;
    let (signing, trust) = platform_runtime::signing::generate_dev_keypair();
    let secret_hex = hex::encode(signing.to_bytes());
    fs::write(out.join("dev.secret.hex"), format!("{secret_hex}\n"))?;
    let keys = serde_json::json!({ "keys": [trust] });
    let trust_dir = root().join("packages/trust");
    fs::create_dir_all(&trust_dir)?;
    fs::write(
        trust_dir.join("publisher_keys.json"),
        serde_json::to_vec_pretty(&keys)?,
    )?;
    fs::write(out.join("publisher_keys.json"), serde_json::to_vec_pretty(&keys)?)?;
    println!("Wrote dev keypair under {}", out.display());
    println!("Trust store → {}", trust_dir.join("publisher_keys.json").display());
    Ok(())
}

fn sign_pkg(args: &[String]) -> Result<()> {
    let mut secret: Option<String> = None;
    let mut kid = "dev".to_string();
    let mut source: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--secret" => {
                i += 1;
                secret = Some(fs::read_to_string(args.get(i).context("--secret path")?)?.trim().to_string());
            }
            "--kid" => {
                i += 1;
                kid = args.get(i).context("--kid value")?.clone();
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(args.get(i).context("--out path")?));
            }
            other if other.starts_with('-') => bail!("unknown flag `{other}`"),
            other => {
                if source.is_some() {
                    bail!("unexpected argument `{other}`");
                }
                source = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }
    let source = source.context("usage: cargo xtask plugins sign <dir> --secret <hexfile> [--out file.chaska]")?;
    let secret = secret.context("--secret required")?;
    let signing = platform_runtime::signing::signing_key_from_hex(&secret)
        .map_err(|e| anyhow!(e.to_string()))?;
    let out = out.unwrap_or_else(|| {
        let id = source.file_name().and_then(|s| s.to_str()).unwrap_or("pkg");
        root().join("packages/registry").join(format!("{id}.chaska"))
    });
    platform_runtime::signing::write_signed_archive(&source, &out, &kid, &signing)
        .map_err(|e| anyhow!(e.to_string()))?;
    println!("Signed {}", out.display());
    Ok(())
}

fn verify_pkg(args: &[String]) -> Result<()> {
    let path = PathBuf::from(args.first().context("usage: cargo xtask plugins verify <file.chaska>")?);
    let (manifest, sig) = platform_runtime::signing::verify_archive(&path)
        .map_err(|e| anyhow!(e.to_string()))?;
    println!(
        "OK {}@{} kid={} sha256={}",
        manifest.get("id").and_then(|v| v.as_str()).unwrap_or("?"),
        manifest.get("version").and_then(|v| v.as_str()).unwrap_or("?"),
        sig.kid,
        sig.content_sha256
    );
    Ok(())
}

fn declarative_root() -> PathBuf {
    root().join("packages/declarative")
}

fn install_decl(args: &[String]) -> Result<()> {
    let mut force = false;
    let mut enable = false;
    let mut path_arg: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            "--enable" => enable = true,
            other if other.starts_with('-') => bail!("unknown flag `{other}`"),
            other => {
                if path_arg.is_some() {
                    bail!("usage: cargo xtask plugins install-decl <path> [--force] [--enable]");
                }
                path_arg = Some(other);
            }
        }
    }
    let Some(path_arg) = path_arg else {
        bail!("usage: cargo xtask plugins install-decl <path> [--force] [--enable]");
    };
    let source = Path::new(path_arg);
    let source = if source.is_absolute() {
        source.to_path_buf()
    } else {
        root().join(source)
    };
    let manifest_path = if source.is_file() {
        source.clone()
    } else {
        source.join("manifest.json")
    };
    if !manifest_path.is_file() {
        bail!("missing manifest.json at {}", manifest_path.display());
    }
    let package_dir = manifest_path.parent().unwrap_or(source.as_path());
    if package_dir.join("SIGNATURE").is_file() {
        platform_runtime::signing::verify_installed_dir(package_dir)
            .map_err(|e| anyhow!("signature verification failed: {e}"))?;
    }
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let pkg = platform_declarative::validate_package_value(&value)
        .map_err(|err| anyhow!("invalid declarative package: {err}"))?;

    let dest = declarative_root().join(&pkg.id);
    if dest.exists() {
        if !force {
            bail!("{} already exists; pass --force to replace", dest.display());
        }
        fs::remove_dir_all(&dest)
            .with_context(|| format!("removing existing {}", dest.display()))?;
    }
    fs::create_dir_all(&dest).with_context(|| format!("creating {}", dest.display()))?;
    fs::write(dest.join("manifest.json"), serde_json::to_vec_pretty(&pkg)?)
        .with_context(|| format!("writing {}", dest.join("manifest.json").display()))?;

    let assets_src = manifest_path
        .parent()
        .map(|parent| parent.join("assets"))
        .filter(|path| path.is_dir());
    if let Some(assets_src) = assets_src {
        copy_tree(&assets_src, &dest.join("assets"))?;
    }

    if enable {
        let grants = serde_json::json!({
            "enabled": true,
            "granted_permissions": pkg.permissions,
        });
        fs::write(
            dest.join("enabled.json"),
            serde_json::to_vec_pretty(&grants)?,
        )
        .with_context(|| format!("writing {}", dest.join("enabled.json").display()))?;
    }

    println!(
        "Installed declarative package `{}` v{} → {}",
        pkg.id,
        pkg.version,
        dest.display()
    );
    if enable {
        println!(
            "Wrote enabled.json (grants {:?}); runtime sync will enable after migrate/boot.",
            pkg.permissions
        );
    } else {
        println!("Package is installed disabled; enable via API or --enable.");
    }
    Ok(())
}

fn remove_decl(args: &[String]) -> Result<()> {
    let Some(id) = args.first() else {
        bail!("usage: cargo xtask plugins remove-decl <id>");
    };
    let dest = declarative_root().join(id);
    if !dest.exists() {
        bail!(
            "declarative package `{id}` is not installed at {}",
            dest.display()
        );
    }
    fs::remove_dir_all(&dest).with_context(|| format!("removing {}", dest.display()))?;
    println!("Removed declarative package `{id}`");
    Ok(())
}

fn wasm_root() -> PathBuf {
    root().join("packages/wasm")
}

fn install_wasm(args: &[String]) -> Result<()> {
    let mut force = false;
    let mut enable = false;
    let mut path_arg: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            "--enable" => enable = true,
            other if other.starts_with('-') => bail!("unknown flag `{other}`"),
            other => {
                if path_arg.is_some() {
                    bail!("usage: cargo xtask plugins install-wasm <path> [--force] [--enable]");
                }
                path_arg = Some(other);
            }
        }
    }
    let Some(path_arg) = path_arg else {
        bail!("usage: cargo xtask plugins install-wasm <path> [--force] [--enable]");
    };
    let source = Path::new(path_arg);
    let source = if source.is_absolute() {
        source.to_path_buf()
    } else {
        root().join(source)
    };
    let manifest_path = if source.is_file() {
        source.clone()
    } else {
        source.join("manifest.json")
    };
    if !manifest_path.is_file() {
        bail!("missing manifest.json at {}", manifest_path.display());
    }
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let tier = value.get("tier").and_then(|v| v.as_str()).unwrap_or("");
    if tier != "sandbox" {
        bail!("sandbox package tier must be \"sandbox\" (got {tier:?})");
    }
    let package_dir = manifest_path.parent().unwrap_or(source.as_path());
    if package_dir.join("SIGNATURE").is_file() {
        platform_runtime::signing::verify_installed_dir(package_dir)
            .map_err(|e| anyhow!("signature verification failed: {e}"))?;
    }
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("manifest needs id"))?
        .to_string();
    let version = value
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("0.1.0")
        .to_string();
    let permissions: Vec<String> = value
        .get("permissions")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let dest = wasm_root().join(&id);
    if dest.exists() {
        if !force {
            bail!("{} already exists; pass --force to replace", dest.display());
        }
        fs::remove_dir_all(&dest)
            .with_context(|| format!("removing existing {}", dest.display()))?;
    }
    fs::create_dir_all(&dest).with_context(|| format!("creating {}", dest.display()))?;
    fs::write(
        dest.join("manifest.json"),
        serde_json::to_vec_pretty(&value)?,
    )
    .with_context(|| format!("writing {}", dest.join("manifest.json").display()))?;

    let wasm_src = manifest_path
        .parent()
        .map(|p| p.join("plugin.wasm"))
        .filter(|p| p.is_file());
    if let Some(wasm_src) = wasm_src {
        fs::copy(&wasm_src, dest.join("plugin.wasm"))
            .with_context(|| format!("copying {}", wasm_src.display()))?;
    } else {
        println!("note: no plugin.wasm — runtime uses the native gift guest for id=gift");
    }

    // Phase 10: optional sandboxed UI assets.
    let ui_src = manifest_path.parent().map(|p| p.join("ui")).filter(|p| p.is_dir());
    if let Some(ui_src) = ui_src {
        let ui_dest = dest.join("ui");
        copy_dir(&ui_src, &ui_dest)
            .with_context(|| format!("copying UI from {}", ui_src.display()))?;
    }

    if enable {
        let grants = serde_json::json!({
            "enabled": true,
            "granted_permissions": permissions,
        });
        fs::write(
            dest.join("enabled.json"),
            serde_json::to_vec_pretty(&grants)?,
        )?;
    }

    println!(
        "Installed sandbox package `{id}` v{version} → {}",
        dest.display()
    );
    Ok(())
}

fn remove_wasm(args: &[String]) -> Result<()> {
    let Some(id) = args.first() else {
        bail!("usage: cargo xtask plugins remove-wasm <id>");
    };
    let dest = wasm_root().join(id);
    if !dest.exists() {
        bail!(
            "sandbox package `{id}` is not installed at {}",
            dest.display()
        );
    }
    fs::remove_dir_all(&dest).with_context(|| format!("removing {}", dest.display()))?;
    println!("Removed sandbox package `{id}`");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Package metadata + checksums
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct PluginPackageMeta {
    id: String,
    version: String,
    kernel_api: String,
    content_sha256: String,
}

const PACKAGE_META_FILE: &str = "plugin.package.json";

fn package_cmd(args: &[String]) -> Result<()> {
    let Some(id) = args.first() else {
        bail!("usage: cargo xtask plugins package <id>");
    };
    validate_id(id)?;
    let crate_dir = root().join("crates/plugins").join(id);
    if !crate_dir.is_dir() {
        bail!("crates/plugins/{id} does not exist");
    }
    let meta = write_package_meta(&crate_dir, id, None)?;
    println!(
        "Wrote {} (sha256 {})",
        crate_dir.join(PACKAGE_META_FILE).display(),
        meta.content_sha256
    );
    Ok(())
}

fn package_version(crate_dir: &Path) -> Result<String> {
    let text = fs::read_to_string(crate_dir.join("Cargo.toml"))?;
    let doc: DocumentMut = text.parse()?;
    doc.get("package")
        .and_then(Item::as_table_like)
        .and_then(|table| table.get("version"))
        .and_then(Item::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{} has no package.version", crate_dir.display()))
}

fn hash_package_content(crate_dir: &Path) -> Result<String> {
    let mut paths = Vec::new();
    collect_hash_paths(crate_dir, crate_dir, &mut paths)?;
    let ui = crate_dir.join("ui");
    if ui.is_dir() {
        collect_hash_paths(&ui, crate_dir, &mut paths)?;
    }
    paths.sort();
    let mut hasher = Sha256::new();
    for relative in paths {
        let absolute = crate_dir.join(&relative);
        let bytes = fs::read(&absolute)
            .with_context(|| format!("reading {} for package checksum", absolute.display()))?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn collect_hash_paths(dir: &Path, root: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(
            name.as_ref(),
            "target" | ".git" | "node_modules" | PACKAGE_META_FILE
        ) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_hash_paths(&path, root, out)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push(relative);
        }
    }
    Ok(())
}

fn write_package_meta(
    crate_dir: &Path,
    id: &str,
    version: Option<&str>,
) -> Result<PluginPackageMeta> {
    let version = match version {
        Some(value) => value.to_string(),
        None => package_version(crate_dir)?,
    };
    let content_sha256 = hash_package_content(crate_dir)?;
    let meta = PluginPackageMeta {
        id: id.to_string(),
        version,
        kernel_api: "^1.0".into(),
        content_sha256,
    };
    let text = serde_json::to_string_pretty(&meta)? + "\n";
    fs::write(crate_dir.join(PACKAGE_META_FILE), text)?;
    Ok(meta)
}

fn verify_package_meta(crate_dir: &Path, expected_id: &str) -> Result<()> {
    let path = crate_dir.join(PACKAGE_META_FILE);
    if !path.is_file() {
        bail!(
            "{} is missing; run `cargo xtask plugins package <id>` or `plugins new` to create it. \
             Trust step: checksum + operator-trusted deploy (signing deferred).",
            path.display()
        );
    }
    let meta: PluginPackageMeta = serde_json::from_str(&fs::read_to_string(&path)?)
        .with_context(|| format!("parsing {}", path.display()))?;
    if meta.id != expected_id {
        bail!(
            "plugin.package.json id `{}` does not match package id `{expected_id}`",
            meta.id
        );
    }
    let actual = hash_package_content(crate_dir)?;
    if actual != meta.content_sha256 {
        bail!(
            "plugin.package.json checksum mismatch for `{expected_id}` \
             (declared {}, computed {actual})",
            meta.content_sha256
        );
    }
    Ok(())
}

fn snapshot_existing_plugin(crate_dir: &Path, id: &str) -> Result<()> {
    if !crate_dir.is_dir() {
        return Ok(());
    }
    let version = package_version(crate_dir).unwrap_or_else(|_| "unknown".into());
    let stamp = chrono_stamp();
    let disabled = root().join("crates/plugins-disabled");
    fs::create_dir_all(&disabled)?;
    let dest = disabled.join(format!("{id}-{version}-{stamp}"));
    if dest.exists() {
        bail!(
            "package rollback snapshot {} already exists; refusing to overwrite",
            dest.display()
        );
    }
    copy_tree(crate_dir, &dest)?;
    let ui = root().join("src/plugins").join(id);
    if ui.is_dir() {
        copy_tree(&ui, &dest.join("ui"))?;
    }
    println!(
        "Kept previous package tree at {} for rollback (restore manually, then `cargo xtask plugins sync`).",
        dest.display()
    );
    Ok(())
}

fn chrono_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}

fn print_help() {
    println!(
        "\
Usage: cargo xtask plugins <command>

Commands:
  sync                 Regenerate crates/shop-api/src/compose.rs from shop-api dependencies
  check                Fail if compose.rs is out of date (CI)
  list                 Print the compiled plugins, in dependency order
  install <path>       Copy a plugin crate in, wire it up and rebuild
  install-decl <path>  Validate and install a Phase 7 declarative package (no code)
  install-wasm <path>  Install a Phase 8 sandbox package (manifest + optional plugin.wasm)
  remove <id>          Unwire a plugin; keeps its data unless --purge
  remove-decl <id>     Remove an installed declarative package from packages/declarative
  remove-wasm <id>     Remove an installed sandbox package from packages/wasm
  build-guest [name]   Build WIT component guest (default: adjust-bill-gift → fixtures/wasm-gift/plugin.wasm)
  new <id>             Scaffold a new plugin crate (--ui also scaffolds the Svelte descriptor)
  package <id>         Regenerate plugin.package.json checksum for an in-tree plugin
  gen-key|sign|verify  Package signing helpers (see docs/architecture/package-signing.md)

Flags:
  --force              Replace an existing plugin directory on install
  --keep-source        On remove, leave the crate on disk but stop composing it
  --purge              On remove, run uninstall.sql and delete bookkeeping rows
  --embedded           On purge, use the desktop till's bundled database
  --ui                 On new, add a UI descriptor and a placeholder screen
  --enable             On install-decl/install-wasm, write enabled.json grants"
    );
}

// ---------------------------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------------------------

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("xtask lives in crates/xtask")
        .to_path_buf()
}

fn shop_api_manifest() -> PathBuf {
    root().join("crates/shop-api/Cargo.toml")
}

fn compose_path() -> PathBuf {
    root().join("crates/shop-api/src/compose.rs")
}

// ---------------------------------------------------------------------------------------------
// Composition root
// ---------------------------------------------------------------------------------------------

struct PluginCrate {
    id: String,
    ident: String,
    feature: String,
}

fn plugin_crates() -> Result<Vec<PluginCrate>> {
    let text = fs::read_to_string(shop_api_manifest()).context("reading shop-api/Cargo.toml")?;
    let doc: DocumentMut = text.parse().context("parsing shop-api/Cargo.toml")?;
    let mut plugins = Vec::new();
    if let Some(table) = doc.get("dependencies").and_then(Item::as_table_like) {
        for (name, _) in table.iter() {
            if let Some(id) = name.strip_prefix("plugin-") {
                plugins.push(PluginCrate {
                    id: id.to_string(),
                    ident: name.replace('-', "_"),
                    feature: name.to_string(),
                });
            }
        }
    }
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(plugins)
}

fn render(plugins: &[PluginCrate]) -> String {
    let mut out = String::new();
    out.push_str("// @generated by `cargo xtask plugins sync` — do not edit by hand.\n");
    out.push_str("// Source of truth: the `plugin-*` entries in crates/shop-api/Cargo.toml.\n\n");
    out.push_str("use std::sync::Arc;\n\n");
    out.push_str("use platform_kernel::plugin::Plugin;\n\n");
    out.push_str("#[allow(clippy::vec_init_then_push)]\npub fn plugins() -> Vec<Arc<dyn Plugin>> {\n    #[allow(unused_mut)]\n    let mut plugins: Vec<Arc<dyn Plugin>> = Vec::new();\n");
    for plugin in plugins {
        out.push_str(&format!(
            "    #[cfg(feature = \"{}\")]\n    plugins.push({}::plugin());\n",
            plugin.feature, plugin.ident
        ));
    }
    out.push_str("    plugins\n}\n\n");
    out.push_str(
        "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    \
         fn every_compiled_plugin_has_a_valid_manifest() {\n        \
         let catalog = platform_kernel::registry::PluginCatalog::build(plugins())\n            \
         .expect(\"compiled plugin set must form a valid catalog\");\n        \
         for manifest in catalog.manifests() {\n            \
         manifest.validate().expect(\"manifest validates\");\n        }\n    }\n}\n",
    );
    out
}

fn sync() -> Result<()> {
    let plugins = plugin_crates()?;
    let rendered = render(&plugins);
    let path = compose_path();
    if fs::read_to_string(&path).ok().as_deref() == Some(rendered.as_str()) {
        println!(
            "compose.rs is already up to date ({} plugins)",
            plugins.len()
        );
        return Ok(());
    }
    fs::write(&path, rendered).with_context(|| format!("writing {}", path.display()))?;
    println!("Wrote {} ({} plugins)", path.display(), plugins.len());
    Ok(())
}

/// Test hook: set `CHASKA_XTASK_FAIL_AT` to a stage name to abort install/remove mid-flight.
fn maybe_fault(stage: &str) -> Result<()> {
    if std::env::var("CHASKA_XTASK_FAIL_AT").ok().as_deref() == Some(stage) {
        bail!("injected failure at {stage}");
    }
    Ok(())
}

fn check() -> Result<()> {
    maybe_fault("check")?;
    let plugins = plugin_crates()?;
    let rendered = render(&plugins);
    let current = fs::read_to_string(compose_path()).unwrap_or_default();
    if current != rendered {
        bail!(
            "compose.rs is out of date; run `cargo xtask plugins sync`\n  \
             ({} plugin crates are wired into shop-api)",
            plugins.len()
        );
    }
    let manifests = compiled_manifests()?;
    for plugin in &plugins {
        let dir = root().join("crates/plugins").join(&plugin.id);
        let text = fs::read_to_string(dir.join("src/lib.rs"))
            .with_context(|| format!("wired plugin {} has no src/lib.rs", plugin.id))?;
        if !text.contains(&format!("PluginManifest::v1(\"{}\"", plugin.id)) {
            bail!(
                "plugin-{} Rust manifest id does not match its crate name",
                plugin.id
            );
        }
        validate_manifest_dependencies(plugin, &manifests)?;
    }
    for entry in fs::read_dir(root().join("crates/plugins"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if !plugins.iter().any(|plugin| plugin.id == id) {
            bail!("crates/plugins/{id} is neither wired nor explicitly disabled");
        }
    }
    let manifest_path = root().join("target/plugin-manifests.json");
    fs::create_dir_all(manifest_path.parent().expect("target directory"))?;
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifests)?)?;
    run("node", &["scripts/codegen-plugin-ui.mjs"], &root())?;
    run(
        "node",
        &[
            "scripts/check-plugin-ui.mjs",
            manifest_path.to_str().expect("target path is UTF-8"),
        ],
        &root(),
    )?;
    println!("Composition is valid ({} plugins)", plugins.len());
    Ok(())
}

fn compiled_manifests() -> Result<Vec<serde_json::Value>> {
    // Validate against the full opt-in set so soft-removed packs still have a consistent catalog.
    let output = Command::new("cargo")
        .args([
            "run",
            "-q",
            "-p",
            "shop-api",
            "--no-default-features",
            "--features",
            "plugins-all",
            "--",
            "--list-plugins-json",
        ])
        .current_dir(root())
        .output()
        .context("reading compiled plugin manifests")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("could not build the plugin catalog to validate dependencies: {stderr}");
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn validate_manifest_dependencies(
    plugin: &PluginCrate,
    manifests: &[serde_json::Value],
) -> Result<()> {
    let manifest = manifests
        .iter()
        .find(|manifest| manifest["id"] == plugin.id)
        .ok_or_else(|| {
            anyhow!(
                "plugin {} is missing from the compiled manifest catalog",
                plugin.id
            )
        })?;
    let mut declared = std::collections::BTreeSet::new();
    for field in ["requires", "optional"] {
        if let Some(dependencies) = manifest[field].as_array() {
            for dependency in dependencies {
                if let Some(id) = dependency["id"].as_str() {
                    declared.insert(id.to_string());
                }
            }
        }
    }
    let manifest_path = root()
        .join("crates/plugins")
        .join(&plugin.id)
        .join("Cargo.toml");
    let source: DocumentMut = fs::read_to_string(&manifest_path)?.parse()?;
    let mut cargo = std::collections::BTreeSet::new();
    if let Some(deps) = source.get("dependencies").and_then(Item::as_table_like) {
        for (name, _) in deps.iter() {
            if let Some(id) = name.strip_prefix("plugin-") {
                cargo.insert(id.to_string());
            }
        }
    }
    if let Some(missing) = cargo.difference(&declared).next() {
        bail!("plugin-{} directly depends on plugin-{missing} in Cargo.toml but does not declare it in requires or optional", plugin.id);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Install / remove / list / new
// ---------------------------------------------------------------------------------------------

fn install(args: &[String]) -> Result<()> {
    let mut source: Option<PathBuf> = None;
    let mut force = false;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            other if other.starts_with("--") => bail!("unknown flag `{other}`"),
            other => source = Some(PathBuf::from(other)),
        }
    }
    let Some(source) = source else {
        bail!("usage: cargo xtask plugins install <path> [--force]");
    };
    let source = source
        .canonicalize()
        .with_context(|| format!("cannot open {}", source.display()))?;

    let manifest_path = source.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .with_context(|| format!("{} is not a crate (no Cargo.toml)", source.display()))?;
    let doc: DocumentMut = manifest.parse().context("parsing the plugin Cargo.toml")?;
    let package = doc
        .get("package")
        .and_then(Item::as_table_like)
        .and_then(|table| table.get("name"))
        .and_then(Item::as_str)
        .ok_or_else(|| anyhow!("the plugin Cargo.toml has no package.name"))?;
    let id = package
        .strip_prefix("plugin-")
        .ok_or_else(|| anyhow!("package name `{package}` must start with `plugin-`"))?;
    validate_id(id)?;

    let lib_path = source.join("src/lib.rs");
    let lib = fs::read_to_string(&lib_path)
        .with_context(|| format!("{} has no src/lib.rs", source.display()))?;
    if !lib.contains("pub fn plugin(") {
        bail!(
            "plugins/<id>/src/lib.rs must expose `pub fn plugin() -> Arc<dyn Plugin>` so the \
             composition root can mount it"
        );
    }
    verify_package_meta(&source, id)?;

    let destination = root().join("crates/plugins").join(id);
    if destination.exists() {
        if !force {
            bail!("crates/plugins/{id} already exists; pass --force to replace it");
        }
        snapshot_existing_plugin(&destination, id)?;
    }
    let ui_source = source.join("ui");
    let ui_destination = root().join("src/plugins").join(id);
    if ui_source.is_dir() && ui_destination.exists() && !force {
        bail!("src/plugins/{id} already exists; pass --force to replace it");
    }
    with_workspace_transaction(
        vec![
            destination.clone(),
            ui_destination.clone(),
            shop_api_manifest(),
            compose_path(),
            root().join("Cargo.lock"),
            root().join("dist"),
            root().join("crates/plugins-disabled"),
        ],
        || {
            if destination.exists() {
                fs::remove_dir_all(&destination)?;
            }
            copy_dir(&source, &destination)?;
            if ui_source.is_dir() {
                if ui_destination.exists() {
                    fs::remove_dir_all(&ui_destination)?;
                }
                copy_dir(&ui_source, &ui_destination)?;
            }
            add_dependency(id)?;
            sync()?;
            maybe_fault("after-sync")?;
            // Validate composition (and regenerate UI manifests) before rebuilding the SPA.
            maybe_fault("before-check")?;
            check()?;
            if ui_destination.is_dir() {
                run(npm(), &["run", "build"], &root())?;
            }
            Ok(())
        },
    )?;

    println!();
    println!("Plugin `{id}` is wired into the till.");
    println!("Next: `npm run app`, then turn it on in Settings → Plugins.");
    Ok(())
}

fn remove(args: &[String]) -> Result<()> {
    let mut id: Option<String> = None;
    let mut purge = false;
    let mut keep_source = false;
    let mut embedded = false;
    for arg in args {
        match arg.as_str() {
            "--purge" => purge = true,
            "--keep-source" => keep_source = true,
            "--embedded" => embedded = true,
            other if other.starts_with("--") => bail!("unknown flag `{other}`"),
            other => id = Some(other.to_string()),
        }
    }
    let Some(id) = id else {
        bail!("usage: cargo xtask plugins remove <id> [--purge] [--keep-source] [--embedded]");
    };
    validate_id(&id)?;

    let crate_dir = root().join("crates/plugins").join(&id);
    let disabled_dir = root().join("crates/plugins-disabled").join(&id);
    if !crate_dir.is_dir() && !disabled_dir.is_dir() {
        bail!("plugin `{id}` is not in crates/plugins or crates/plugins-disabled");
    }

    let ui = root().join("src/plugins").join(&id);
    let ui_existed = ui.exists();
    with_workspace_transaction(
        vec![
            crate_dir.clone(),
            disabled_dir.clone(),
            ui.clone(),
            shop_api_manifest(),
            compose_path(),
            root().join("Cargo.lock"),
            root().join("dist"),
            root().join("crates/plugins-disabled"),
        ],
        || {
            remove_dependency(&id)?;
            sync()?;
            maybe_fault("remove-after-sync")?;
            fs::create_dir_all(root().join("crates/plugins-disabled"))?;
            if crate_dir.is_dir() {
                if disabled_dir.exists() {
                    bail!("crates/plugins-disabled/{id} already exists; refusing to replace it");
                }
                fs::rename(&crate_dir, &disabled_dir)
                    .with_context(|| format!("moving crates/plugins/{id} out of the workspace"))?;
            }
            if !keep_source && ui.exists() {
                fs::remove_dir_all(&ui)?;
            }
            maybe_fault("remove-before-check")?;
            check()?;
            // Rebuild even when the UI directory was removed, otherwise the
            // bundled production frontend keeps the deleted plugin's chunks.
            if ui_existed {
                run(npm(), &["run", "build"], &root())?;
            }
            if purge {
                let sql = disabled_dir.join("uninstall.sql");
                let sql = if sql.is_file() {
                    Some(sql)
                } else {
                    crate_dir
                        .join("uninstall.sql")
                        .is_file()
                        .then(|| crate_dir.join("uninstall.sql"))
                };
                purge_plugin(&id, embedded, sql.as_deref())?;
            }
            Ok(())
        },
    )?;

    if purge {
        println!("Purged `{id}`: tables dropped by uninstall.sql, bookkeeping rows deleted.");
    } else {
        println!("Removed `{id}`. Its tables and settings are untouched.");
    }
    Ok(())
}

fn purge_plugin(id: &str, embedded: bool, sql: Option<&Path>) -> Result<()> {
    let mut command: Vec<String> = vec![
        "run".into(),
        "-q".into(),
        "-p".into(),
        "shop-api".into(),
        "--".into(),
        "--purge-plugin".into(),
        id.into(),
    ];
    if embedded {
        command.push("--embedded".into());
    }
    if let Some(sql) = sql {
        command.push("--sql".into());
        command.push(sql.to_string_lossy().into_owned());
    }
    let borrowed: Vec<&str> = command.iter().map(String::as_str).collect();
    run("cargo", &borrowed, &root())
}

fn list() -> Result<()> {
    run(
        "cargo",
        &["run", "-q", "-p", "shop-api", "--", "--list-plugins"],
        &root(),
    )
}

fn scaffold(args: &[String]) -> Result<()> {
    let mut id: Option<String> = None;
    let mut with_ui = false;
    for arg in args {
        match arg.as_str() {
            "--ui" => with_ui = true,
            other if other.starts_with("--") => bail!("unknown flag `{other}`"),
            other => id = Some(other.to_string()),
        }
    }
    let Some(id) = id else {
        bail!("usage: cargo xtask plugins new <id> [--ui]");
    };
    validate_id(&id)?;

    let crate_dir = root().join("crates/plugins").join(&id);
    if crate_dir.exists() {
        bail!("crates/plugins/{id} already exists");
    }
    fs::create_dir_all(crate_dir.join("src"))?;
    fs::create_dir_all(crate_dir.join("migrations"))?;

    let struct_name = format!("{}Plugin", pascal_case(&id));
    let title = title_case(&id);

    fs::write(
        crate_dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"plugin-{id}\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\n\n\
             [dependencies]\nasync-trait = \"0.1\"\naxum = {{ version = \"0.8\", features = [\"json\"] }}\n\
             platform-kernel = {{ path = \"../../platform-kernel\" }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\n\
             serde_json = \"1\"\nsqlx = {{ version = \"0.8\", default-features = false, features = [\"runtime-tokio\", \"tls-rustls\", \"postgres\", \"uuid\"] }}\n"
        ),
    )?;
    fs::write(
        crate_dir.join("src/lib.rs"),
        format!(
            "use std::sync::Arc;\n\n\
             use platform_kernel::contract::Registrar;\n\
             use platform_kernel::manifest::PluginManifest;\n\
             use platform_kernel::migrate::Migration;\n\
             use platform_kernel::permission::Permission;\n\
             use platform_kernel::plugin::Plugin;\n\
             use platform_kernel::routes::{{PluginRoutes, RegistrationError}};\n\n\
             pub struct {struct_name};\n\n\
             /// Composition handle consumed by the generated `shop-api` plugin list.\n\
             pub fn plugin() -> Arc<dyn Plugin> {{\n    Arc::new({struct_name})\n}}\n\n\
             impl Plugin for {struct_name} {{\n    \
             fn manifest(&self) -> PluginManifest {{\n        \
             let mut manifest = PluginManifest::v1(\"{id}\", \"{title}\", \"0.1.0\");\n        \
             manifest.description = \"TODO: describe this plugin.\".into();\n        \
             manifest.permissions = vec![\n            \
             Permission::new(\"{id}.read\"),\n            \
             Permission::new(\"{id}.write\"),\n        ];\n        \
             manifest\n    }}\n\n    \
             fn migrations(&self) -> &'static [Migration] {{\n        &[]\n    }}\n\n    \
             fn register(&self, _registrar: &mut Registrar) {{}}\n\n    \
             fn routes(&self, _routes: &mut PluginRoutes) -> Result<(), RegistrationError> {{\n        Ok(())\n    }}\n}}\n"
        ),
    )?;
    fs::write(
        crate_dir.join("migrations/.gitkeep"),
        "Plugin SQL migrations live here. Migration::new(1, \"name\", include_str!(\"../migrations/001_x.sql\")).\n",
    )?;
    write_package_meta(&crate_dir, &id, Some("0.1.0"))?;

    if with_ui {
        let ui_dir = root().join("src/plugins").join(&id);
        fs::create_dir_all(ui_dir.join("screens"))?;
        fs::write(
            ui_dir.join("index.ts"),
            format!(
                "import {{ defineUiPlugin }} from '../../platform/registry'\n\
                 import {{ metadata }} from './manifest.generated'\n\n\
                 export const {id}Plugin = defineUiPlugin({{\n  ...metadata,\n  \
                 pages: [\n    \
                 {{ path: '/{id}', title: '{title}', permission: '{id}.read', load: () => import('./screens/HomePage.svelte') }},\n  \
                 ],\n}})\n"
            ),
        )?;
        fs::write(
            ui_dir.join("manifest.generated.ts"),
            format!(
                "/* Placeholder until `cargo xtask plugins check` regenerates from Rust. */\n\
                 import type {{ UiPlugin }} from '../../platform/registry'\n\n\
                 export const metadata = {{\n  id: '{id}',\n  requiresBackend: true as const,\n  \
                 permissions: ['{id}.read', '{id}.write'] as string[],\n  \
                 nav: [{{ id: '{id}', label: '{title}', href: '/{id}', permission: '{id}.read', order: 60 }}] as UiPlugin['nav'],\n  \
                 settingsPages: [] as UiPlugin['settingsPages'],\n  \
                 reportPages: [] as UiPlugin['reportPages'],\n  \
                 slotsProvided: [] as string[],\n  \
                 contributions: [] as Array<{{ id: string; slot: string; order: number }}>,\n}}\n"
            ),
        )?;
        fs::write(
            ui_dir.join("screens/HomePage.svelte"),
            format!("<main class=\"stage\">\n  <h1>{title}</h1>\n  <p>Replace this screen with the plugin's content.</p>\n</main>\n"),
        )?;
    }

    add_dependency(&id)?;
    sync()?;
    run("cargo", &["check", "-p", "shop-api"], &root())?;
    if with_ui {
        run(npm(), &["run", "build"], &root())?;
    }

    println!();
    println!("Created plugin `{id}`. Run `npm run app`, then enable it in Settings → Plugins.");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------------------------

fn add_dependency(id: &str) -> Result<()> {
    let path = shop_api_manifest();
    let text = fs::read_to_string(&path)?;
    let mut doc: DocumentMut = text.parse()?;
    let key = format!("plugin-{id}");
    let present = doc
        .get("dependencies")
        .and_then(Item::as_table_like)
        .map(|table| table.contains_key(&key))
        .unwrap_or(false);
    if present {
        return Ok(());
    }
    let mut inline = toml_edit::InlineTable::new();
    inline.insert("path", Value::from(format!("../plugins/{id}")));
    inline.insert("optional", Value::from(true));
    if let Some(table) = doc
        .get_mut("dependencies")
        .and_then(Item::as_table_like_mut)
    {
        table.insert(&key, Item::Value(Value::InlineTable(inline)));
    } else {
        bail!("crates/shop-api/Cargo.toml has no [dependencies] table");
    }
    let features = doc
        .get_mut("features")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| anyhow!("crates/shop-api/Cargo.toml has no [features] table"))?;
    let mut feature_deps = toml_edit::Array::new();
    feature_deps.push(Value::from(format!("dep:{key}")));
    features.insert(&key, Item::Value(Value::Array(feature_deps)));
    let all = features
        .get_mut("plugins-all")
        .and_then(Item::as_array_mut)
        .ok_or_else(|| anyhow!("[features].plugins-all must be an array"))?;
    if !all.iter().any(|value| value.as_str() == Some(&key)) {
        all.push(Value::from(key.clone()));
    }
    fs::write(&path, doc.to_string())?;
    println!("Added {key} to crates/shop-api/Cargo.toml");
    Ok(())
}

fn remove_dependency(id: &str) -> Result<()> {
    let path = shop_api_manifest();
    let text = fs::read_to_string(&path)?;
    let mut doc: DocumentMut = text.parse()?;
    let key = format!("plugin-{id}");
    let removed = doc
        .get_mut("dependencies")
        .and_then(Item::as_table_like_mut)
        .and_then(|table| table.remove(&key))
        .is_some();
    if removed {
        if let Some(features) = doc.get_mut("features").and_then(Item::as_table_like_mut) {
            features.remove(&key);
            if let Some(all) = features.get_mut("plugins-all").and_then(Item::as_array_mut) {
                for index in (0..all.len()).rev() {
                    if all.get(index).and_then(Value::as_str) == Some(&key) {
                        all.remove(index);
                    }
                }
            }
        }
        fs::write(&path, doc.to_string())?;
        println!("Removed {key} from crates/shop-api/Cargo.toml");
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<()> {
    let ok = (2..=32).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(())
    } else {
        bail!("`{id}` is not a valid plugin id (2–32 chars of [a-z0-9_], starting with a letter)")
    }
}

fn copy_dir(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "target" | ".git" | "node_modules" | "ui") {
            continue;
        }
        let from = entry.path();
        let to = destination.join(name.as_ref());
        if entry.file_type()?.is_dir() {
            if matches!(name.as_ref(), "target" | ".git" | "node_modules") {
                continue;
            }
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    Ok(())
}

/// Snapshot the workspace paths an operation edits and restore them if validation fails.
fn with_workspace_transaction<T>(
    paths: Vec<PathBuf>,
    operation: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let backup_root = std::env::temp_dir().join(format!(
        "chaska-xtask-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&backup_root)?;
    let mut snapshots = Vec::new();
    for (index, path) in paths.into_iter().enumerate() {
        let backup = backup_root.join(index.to_string());
        let existed = path.exists();
        if existed {
            if let Err(error) = copy_tree(&path, &backup) {
                let _ = fs::remove_dir_all(&backup_root);
                return Err(error);
            }
        }
        snapshots.push((path, backup, existed));
    }

    match operation() {
        Ok(value) => {
            let _ = fs::remove_dir_all(&backup_root);
            Ok(value)
        }
        Err(error) => {
            let mut restore_error = None;
            for (path, backup, existed) in snapshots.iter().rev() {
                let result = (|| -> Result<()> {
                    if path.is_dir() {
                        fs::remove_dir_all(path)?;
                    } else if path.exists() {
                        fs::remove_file(path)?;
                    }
                    if *existed {
                        copy_tree(backup, path)?;
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    restore_error = Some(err);
                    break;
                }
            }
            let _ = fs::remove_dir_all(&backup_root);
            if let Some(restore_error) = restore_error {
                Err(error.context(format!("workspace rollback also failed: {restore_error:#}")))
            } else {
                Err(error)
            }
        }
    }
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    if source.is_dir() {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(
                name.to_string_lossy().as_ref(),
                "target" | ".git" | "node_modules"
            ) {
                continue;
            }
            copy_tree(&entry.path(), &destination.join(name))?;
        }
    } else {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, destination)
            .with_context(|| format!("backing up {}", source.display()))?;
    }
    Ok(())
}

fn run(program: &str, args: &[&str], cwd: &Path) -> Result<()> {
    println!("$ {program} {}", args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .status()
        .with_context(|| format!("could not start `{program}`"))?;
    if !status.success() {
        bail!("`{program} {}` failed ({status})", args.join(" "));
    }
    Ok(())
}

fn npm() -> &'static str {
    if cfg!(windows) {
        "npm.cmd"
    } else {
        "npm"
    }
}

fn pascal_case(id: &str) -> String {
    id.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

fn title_case(id: &str) -> String {
    id.replace('_', " ")
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod transaction_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "chaska-xtask-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn restores_replaced_and_deleted_paths_after_failure() {
        let root = temp_path();
        let replaced = root.join("plugin");
        let deleted = root.join("ui");
        let created = root.join("new-plugin");
        fs::create_dir_all(&replaced).unwrap();
        fs::create_dir_all(&deleted).unwrap();
        fs::write(replaced.join("Cargo.toml"), "original plugin").unwrap();
        fs::write(deleted.join("main.ts"), "original ui").unwrap();

        let result: Result<()> = with_workspace_transaction(
            vec![replaced.clone(), deleted.clone(), created.clone()],
            || {
                fs::remove_dir_all(&replaced)?;
                fs::create_dir_all(&replaced)?;
                fs::write(replaced.join("Cargo.toml"), "replacement plugin")?;
                fs::remove_dir_all(&deleted)?;
                fs::create_dir_all(&created)?;
                Err(anyhow!("validation failed"))
            },
        );

        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(replaced.join("Cargo.toml")).unwrap(),
            "original plugin"
        );
        assert_eq!(
            fs::read_to_string(deleted.join("main.ts")).unwrap(),
            "original ui"
        );
        assert!(!created.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keeps_changes_after_success() {
        let root = temp_path();
        let path = root.join("plugin");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("Cargo.toml"), "original").unwrap();

        with_workspace_transaction(vec![path.clone()], || {
            fs::write(path.join("Cargo.toml"), "committed")?;
            Ok(())
        })
        .unwrap();

        assert_eq!(
            fs::read_to_string(path.join("Cargo.toml")).unwrap(),
            "committed"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removes_a_new_parent_directory_after_failure() {
        let root = temp_path();
        let parent = root.join("plugins-disabled");
        let nested = parent.join("sample");
        let result: Result<()> = with_workspace_transaction(vec![parent.clone()], || {
            fs::create_dir_all(&nested)?;
            fs::write(nested.join("src.rs"), "partial")?;
            Err(anyhow!("validation failed"))
        });

        assert!(result.is_err());
        assert!(!parent.exists());
        fs::remove_dir_all(root).unwrap();
    }

    fn write_fault_fixture(dir: &Path) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            r#"[package]
name = "plugin-xtaskfault"
version = "0.1.0"
edition = "2021"

[dependencies]
platform-kernel = { path = "../../platform-kernel" }
"#,
        )
        .unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            r#"use std::sync::Arc;
use platform_kernel::contract::Registrar;
use platform_kernel::manifest::PluginManifest;
use platform_kernel::migrate::Migration;
use platform_kernel::plugin::Plugin;
use platform_kernel::routes::{PluginRoutes, RegistrationError};

pub struct XtaskFaultPlugin;

impl Plugin for XtaskFaultPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest::v1("xtaskfault", "Xtask Fault", "0.1.0")
    }
    fn migrations(&self) -> &'static [Migration] { &[] }
    fn register(&self, _: &mut Registrar) {}
    fn routes(&self, _: &mut PluginRoutes) -> Result<(), RegistrationError> { Ok(()) }
}

pub fn plugin() -> Arc<dyn Plugin> {
    Arc::new(XtaskFaultPlugin)
}
"#,
        )
        .unwrap();
    }

    #[test]
    fn install_rolls_back_when_check_is_faulted() {
        let fixture = temp_path().join("plugin-xtaskfault");
        write_fault_fixture(&fixture);
        let plugin_dir = super::root().join("crates/plugins/xtaskfault");
        let compose_before = fs::read_to_string(super::compose_path()).unwrap_or_default();
        let manifest_before = fs::read_to_string(super::shop_api_manifest()).unwrap();
        assert!(
            !plugin_dir.exists(),
            "xtaskfault must not already be installed"
        );

        std::env::set_var("CHASKA_XTASK_FAIL_AT", "after-sync");
        let result = super::install(&[fixture.to_string_lossy().into_owned()]);
        std::env::remove_var("CHASKA_XTASK_FAIL_AT");
        let _ = fs::remove_dir_all(&fixture);

        assert!(result.is_err(), "install should fail from injected fault");
        assert!(
            !plugin_dir.exists(),
            "plugin crate must be rolled back after failure"
        );
        assert_eq!(
            fs::read_to_string(super::compose_path()).unwrap_or_default(),
            compose_before,
            "compose.rs must be restored"
        );
        assert_eq!(
            fs::read_to_string(super::shop_api_manifest()).unwrap(),
            manifest_before,
            "shop-api Cargo.toml must be restored"
        );
    }
}
