use std::error::Error;
use std::fs;
use std::path::PathBuf;

mod assets;
mod css;
mod icons;

const LUCIDE_DIR: &str = "deps/lucide";
const LUCIDE_SCSS_FILE: &str = "lucide.scss";
const LUCIDE_FONT_FILE: &str = "lucide.woff2";
const LUCIDE_TAGS_FILE: &str = "tags.json";
const LUCIDE_VERSION_FILE: &str = "VERSION";
const INSTRUMENT_SANS_DIR: &str = "deps/instrument_sans";
const INSTRUMENT_SANS_FONT_FILE: &str = "InstrumentSans-VariableFont_wdth,wght.woff2";
const INSTRUMENT_SANS_ITALIC_FONT_FILE: &str = "InstrumentSans-Italic-VariableFont_wdth,wght.woff2";
const ICON_NAMES_RS_FILE: &str = "src/icon/icn_names.rs";

pub fn run() -> Result<(), Box<dyn Error>> {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let paths = BuildPaths::new(manifest_dir);

    // Only the `embedded-css` feature compiles `dist/birei.css` into the crate. Without it,
    // applications compile the SCSS themselves, and SCSS edits trigger no Rust rebuild.
    let embedded_css = std::env::var_os("CARGO_FEATURE_EMBEDDED_CSS").is_some();

    css::track_inputs(&paths, embedded_css)?;
    icons::generate_icon_names(&paths)?;
    if embedded_css {
        css::compile_bundle(&paths)?;
    }
    assets::copy_assets(&paths)?;

    Ok(())
}

pub struct BuildPaths {
    pub manifest_dir: PathBuf,
    pub styles_dir: PathBuf,
    pub source_dir: PathBuf,
    pub entrypoint: PathBuf,
    pub output_dir: PathBuf,
    pub output_file: PathBuf,
    pub lucide_scss: PathBuf,
    pub lucide_font: PathBuf,
    pub lucide_tags: PathBuf,
    pub lucide_version: PathBuf,
    pub instrument_sans_font: PathBuf,
    pub instrument_sans_italic_font: PathBuf,
    pub icon_names_rs: PathBuf,
    pub dist_lucide_font: PathBuf,
    pub dist_instrument_sans_font: PathBuf,
    pub dist_instrument_sans_italic_font: PathBuf,
}

impl BuildPaths {
    fn new(manifest_dir: PathBuf) -> Self {
        let styles_dir = manifest_dir.join("styles");
        let source_dir = manifest_dir.join("src");
        let entrypoint = styles_dir.join("index.scss");
        let output_dir = manifest_dir.join("dist");
        let output_file = output_dir.join("birei.css");
        let lucide_dir = manifest_dir.join(LUCIDE_DIR);
        let lucide_scss = lucide_dir.join(LUCIDE_SCSS_FILE);
        let lucide_font = lucide_dir.join(LUCIDE_FONT_FILE);
        let lucide_tags = lucide_dir.join(LUCIDE_TAGS_FILE);
        let lucide_version = lucide_dir.join(LUCIDE_VERSION_FILE);
        let instrument_sans_dir = manifest_dir.join(INSTRUMENT_SANS_DIR);
        let instrument_sans_font = instrument_sans_dir.join(INSTRUMENT_SANS_FONT_FILE);
        let instrument_sans_italic_font =
            instrument_sans_dir.join(INSTRUMENT_SANS_ITALIC_FONT_FILE);
        let icon_names_rs = manifest_dir.join(ICON_NAMES_RS_FILE);
        let dist_lucide_font = output_dir.join(LUCIDE_FONT_FILE);
        let dist_instrument_sans_font = output_dir.join(INSTRUMENT_SANS_FONT_FILE);
        let dist_instrument_sans_italic_font = output_dir.join(INSTRUMENT_SANS_ITALIC_FONT_FILE);

        Self {
            manifest_dir,
            styles_dir,
            source_dir,
            entrypoint,
            output_dir,
            output_file,
            lucide_scss,
            lucide_font,
            lucide_tags,
            lucide_version,
            instrument_sans_font,
            instrument_sans_italic_font,
            icon_names_rs,
            dist_lucide_font,
            dist_instrument_sans_font,
            dist_instrument_sans_italic_font,
        }
    }
}

pub fn write_if_changed(path: &std::path::Path, contents: &[u8]) -> Result<(), Box<dyn Error>> {
    if fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }

    fs::write(path, contents)?;
    Ok(())
}

pub fn copy_if_changed(from: &std::path::Path, to: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let contents = fs::read(from)?;

    if fs::read(to).ok().as_deref() == Some(contents.as_slice()) {
        return Ok(());
    }

    fs::write(to, contents)?;
    Ok(())
}
