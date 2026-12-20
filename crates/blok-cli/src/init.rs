use std::fs;
use std::path::Path;

use blok_core::BlokError;
use serde_json::json;

const PAGE: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>{name}</title>
    <style>
      body { font: 16px system-ui, sans-serif; margin: 2rem; }
      textarea { width: 100%; height: 60vh; font: inherit; }
    </style>
  </head>
  <body>
    <h1>{name}</h1>
    <textarea id="text" placeholder="Type here. It is saved into this file."></textarea>
    <script>
      // Blok Player keeps localStorage in the file; in a plain browser it stays in the browser.
      const text = document.getElementById('text')
      text.value = localStorage.getItem('text') ?? ''
      text.addEventListener('input', () => localStorage.setItem('text', text.value))
    </script>
  </body>
</html>
"#;

/// Writes a source folder that packs into a working document: a page that keeps its text in `localStorage`.
///
/// # Errors
/// `InvalidContainer` when `dir` already holds files, plus `Io`.
pub fn run(dir: &Path, name: Option<&str>) -> Result<(), BlokError> {
    if dir.exists() && fs::read_dir(dir)?.next().is_some() {
        return Err(BlokError::InvalidContainer(format!("{} is not empty", dir.display())));
    }
    fs::create_dir_all(dir.join("app"))?;
    let name = match name {
        Some(name) => name.to_string(),
        None => dir.canonicalize()?.file_name().map_or_else(|| "Document".into(), |n| n.to_string_lossy().into_owned()),
    };
    let manifest = serde_json::to_string_pretty(&json!({ "name": name })).expect("JSON values always serialize");
    fs::write(dir.join("blok.json"), manifest + "\n")?;
    fs::write(dir.join("app/index.html"), PAGE.replace("{name}", &escape_html(&name)))?;
    eprintln!("created {}\nnext: blok dev {}", dir.display(), dir.display());
    Ok(())
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
