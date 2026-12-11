use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

use super::{
    build::stage_epub,
    extract::snapshot,
    publish::{io_error, output_destination, rename_new},
};
use crate::{
    MinamiError, TocDocument,
    epub::{archive, navigation, package, packaging},
};

const MAX_TOC_JSON_BYTES: u64 = 4 * 1024 * 1024;

/// Read the NCX table of contents (`docTitle` and `navPoint` entries in preorder).
pub fn read_toc(path: &Path) -> Result<TocDocument, MinamiError> {
    let mut archive = archive::open(path)?;
    let package_path = package::locate(&mut archive)?;
    let package = package::parse(&mut archive, &package_path)?;
    navigation::read_toc(&mut archive, &package.ncx_path, &package.resources)
}

/// Export the NCX table of contents as pretty UTF-8 JSON to a new file without overwriting.
pub fn export_toc(path: &Path, output: &Path) -> Result<(), MinamiError> {
    let destination = output_destination(output)?;
    let toc = read_toc(path)?;
    let mut json = serde_json::to_vec_pretty(&toc).map_err(|e| {
        io_error(
            "serializing TOC JSON",
            &destination.display().to_string(),
            std::io::Error::other(e),
        )
    })?;
    json.push(b'\n');
    let parent = destination.parent().unwrap_or(Path::new("."));
    let stage = tempfile::Builder::new()
        .prefix(".minami-toc-")
        .tempdir_in(parent)
        .map_err(|e| {
            io_error(
                "creating TOC staging directory",
                &destination.display().to_string(),
                e,
            )
        })?;
    let staged = stage.path().join("toc.json");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .map_err(|e| io_error("creating staged TOC JSON", &staged.display().to_string(), e))?;
    file.write_all(&json)
        .map_err(|e| io_error("writing staged TOC JSON", &staged.display().to_string(), e))?;
    drop(file);
    rename_new(&staged, &destination).map_err(|e| {
        io_error(
            "publishing TOC JSON without replacement",
            &destination.display().to_string(),
            e,
        )
    })?;
    Ok(())
}

/// Read and strictly parse a TOC JSON file with a 4 MiB bound.
pub fn load_toc_json(path: &Path) -> Result<TocDocument, MinamiError> {
    let resource = path.display().to_string();
    let mut file = File::open(path).map_err(|e| io_error("opening TOC JSON", &resource, e))?;
    let metadata = file
        .metadata()
        .map_err(|e| io_error("reading TOC JSON metadata", &resource, e))?;
    if metadata.len() > MAX_TOC_JSON_BYTES {
        return Err(MinamiError::LimitExceeded {
            resource,
            limit: "4 MiB per TOC JSON file",
        });
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_TOC_JSON_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error("reading TOC JSON", &resource, e))?;
    if bytes.len() as u64 > MAX_TOC_JSON_BYTES {
        return Err(MinamiError::LimitExceeded {
            resource,
            limit: "4 MiB per TOC JSON file",
        });
    }
    serde_json::from_slice(&bytes).map_err(|e| crate::epub::invalid(&resource, e.to_string()))
}

/// Write a new EPUB with edited NCX table of contents titles and verify every resource.
pub fn edit_toc(original: &Path, edits: &TocDocument, output: &Path) -> Result<(), MinamiError> {
    let destination = output_destination(output)?;
    let (file, _) = snapshot(original)?;
    let mut archive = archive::from_file(file, &original.display().to_string())?;
    let package_path = package::locate(&mut archive)?;
    let package = package::parse(&mut archive, &package_path)?;
    navigation::parse(&mut archive, &package.ncx_path, &package.resources)?;
    let source = archive.read_xml(&package.ncx_path)?;
    let edited = navigation::edit(&source, &package.ncx_path, edits)?;
    stage_epub(
        &mut archive.into_zip(),
        &BTreeMap::from([(package.ncx_path, edited)]),
        &destination,
        packaging::write,
    )
}
