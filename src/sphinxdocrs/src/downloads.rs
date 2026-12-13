//! Resolve and copy files referenced by Sphinx's `:download:` role.

use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct DownloadTarget {
    pub(crate) source_relative: String,
    source_path: PathBuf,
    output_relative: PathBuf,
}

impl DownloadTarget {
    pub(crate) fn resolve(srcdir: &Path, docname: &str, target: &str) -> Option<Self> {
        if target.contains("://") || target.is_empty() {
            return None;
        }

        let relative_target = target.trim_start_matches('/');
        let source_relative = if target.starts_with('/') {
            PathBuf::from(relative_target)
        } else {
            Path::new(docname)
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(relative_target)
        };
        Self::from_path(srcdir, normalize_relative_path(&source_relative))
    }

    pub(crate) fn from_relative(srcdir: &Path, source_relative: &str) -> Option<Self> {
        Self::from_path(srcdir, normalize_relative_path(Path::new(source_relative)))
    }

    fn from_path(srcdir: &Path, source_relative: PathBuf) -> Option<Self> {
        let source_path = srcdir.join(&source_relative);
        if !source_path.is_file() {
            return None;
        }

        let source_relative = source_relative.to_string_lossy().replace('\\', "/");
        let filename = Path::new(&source_relative).file_name()?.to_string_lossy();
        // Sphinx uses this stable path hash for download URLs; it is an
        // identifier, not a security checksum.
        let digest = format!("{:x}", md5::compute(source_relative.as_bytes()));
        let output_relative = Path::new("_downloads").join(digest).join(filename.as_ref());

        Some(Self {
            source_relative,
            source_path,
            output_relative,
        })
    }

    pub(crate) fn output_uri(&self) -> String {
        self.output_relative.to_string_lossy().replace('\\', "/")
    }

    pub(crate) fn copy_to(&self, outdir: &Path) -> io::Result<()> {
        let destination = outdir.join(&self.output_relative);
        std::fs::create_dir_all(
            destination
                .parent()
                .expect("download target path always has a parent"),
        )?;
        std::fs::copy(&self.source_path, destination)?;
        Ok(())
    }
}

fn normalize_relative_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
            Component::RootDir => normalized.clear(),
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_download_paths_relative_to_the_referencing_document() {
        let srcdir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(srcdir.path().join("guide/files")).unwrap();
        std::fs::write(srcdir.path().join("guide/files/example.txt"), b"download").unwrap();

        let target =
            DownloadTarget::resolve(srcdir.path(), "guide/index", "files/example.txt").unwrap();

        assert_eq!(target.source_relative, "guide/files/example.txt");
        let hash = format!("{:x}", md5::compute(b"guide/files/example.txt".as_slice()));
        assert_eq!(
            target.output_uri(),
            format!("_downloads/{hash}/example.txt")
        );
    }

    #[test]
    fn resolves_source_root_paths_and_parent_traversal() {
        let srcdir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(srcdir.path().join("assets")).unwrap();
        std::fs::write(srcdir.path().join("assets/file.txt"), b"download").unwrap();

        assert!(DownloadTarget::resolve(srcdir.path(), "guide/page", "/assets/file.txt").is_some());
        assert!(
            DownloadTarget::resolve(srcdir.path(), "guide/page", "../assets/file.txt").is_some()
        );
        assert!(
            DownloadTarget::resolve(srcdir.path(), "guide/page", "../../assets/file.txt").is_none()
        );
        assert!(DownloadTarget::resolve(srcdir.path(), "guide/page", "missing.txt").is_none());
        assert!(
            DownloadTarget::resolve(srcdir.path(), "guide/page", "https://example.com/a.zip")
                .is_none()
        );
        assert!(DownloadTarget::resolve(srcdir.path(), "guide/page", "").is_none());
    }
}
