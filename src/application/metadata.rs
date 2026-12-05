use std::{collections::BTreeMap, path::Path};

use super::{build::stage_epub, extract::snapshot, publish::output_destination};
use crate::{
    MetadataEdits, MinamiError,
    epub::{archive, metadata, package, packaging},
};

/// Write a new EPUB with the requested package metadata and verify every resource.
pub fn edit_metadata(
    original: &Path,
    edits: &MetadataEdits,
    output: &Path,
) -> Result<(), MinamiError> {
    let destination = output_destination(output)?;
    let (file, _) = snapshot(original)?;
    let mut archive = archive::from_file(file, &original.display().to_string())?;
    let path = package::locate(&mut archive)?;
    let source = archive.read_xml(&path)?;
    let edited = metadata::edit(&source, &path, edits)?;
    stage_epub(
        &mut archive.into_zip(),
        &BTreeMap::from([(path, edited)]),
        &destination,
        packaging::write,
    )
}
