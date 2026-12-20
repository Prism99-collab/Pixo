//! Write in a private directory beside the destination. A failed conversion
//! or cancellation drops all staged files, including multi-page PDF exports.
use super::{free_name, io, name_of, refuse, unique, Done, R};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::{core::HSTRING, Win32::Storage::FileSystem::MoveFileW};

#[derive(Default)]
pub(super) struct Outputs(Vec<PathBuf>);

impl Outputs {
    pub(super) fn in_folder(&mut self, dest: &Path) -> R<PathBuf> {
        if let Some(path) = self.0.iter().find(|p| p.parent() == Some(dest)) {
            return Ok(path.clone());
        }
        let dir = dest.join(format!(".pixo-{}", unique()));
        io(fs::create_dir(&dir))?;
        self.0.push(dir.clone());
        Ok(dir)
    }

    fn publish_one(&self, path: &Path) -> R<PathBuf> {
        let Some(parent) = self
            .0
            .iter()
            .find(|p| path.parent() == Some(p.as_path()))
            .and_then(|p| p.parent())
        else {
            return refuse("Could not save this file");
        };
        let name = name_of(path);
        let split = if path.is_dir() {
            name.len()
        } else {
            path.file_stem().unwrap_or_default().to_string_lossy().len()
        };
        let (stem, ext) = name.split_at(split);
        let source = HSTRING::from(path.as_os_str());
        // MoveFileW fails if a competing export created the same name.
        // std::fs::rename would silently replace it on Windows.
        for _ in 0..16 {
            let final_path = free_name(parent, stem, ext);
            match unsafe { MoveFileW(&source, &HSTRING::from(final_path.as_os_str())) } {
                Ok(()) => return Ok(final_path),
                Err(_) if final_path.exists() => continue,
                Err(_) => break,
            }
        }
        refuse("Could not save this file")
    }

    pub(super) fn publish(&self, mut result: Done) -> R<Done> {
        let total = result.files.len();
        for i in 0..total {
            let path = &result.files[i];
            match self.publish_one(path) {
                Ok(new) => {
                    if total == 1 {
                        if let Some(rest) = result.note.strip_prefix(&name_of(path)) {
                            result.note = format!("{}{rest}", name_of(&new));
                        }
                    }
                    result.files[i] = new;
                }
                Err(e) if i == 0 => return Err(e),
                Err(e) => {
                    result.files.truncate(i);
                    result.note = format!("Saved {i} of {total} · {e}");
                    return Ok(result);
                }
            }
        }
        Ok(result)
    }
}

impl Drop for Outputs {
    fn drop(&mut self) {
        for dir in &self.0 {
            // Only directories exclusively created by this instance are recorded.
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_late_collision_keeps_both_files_and_updates_the_note() {
        let root = crate::test_dir("late-collision");
        let mut outputs = Outputs::default();
        let dir = outputs.in_folder(&root).unwrap();
        let file = dir.join("photo.jpg");
        fs::write(&file, b"new").unwrap();
        fs::write(root.join("photo.jpg"), b"old").unwrap();
        let result = outputs
            .publish(Done {
                files: vec![file],
                note: "photo.jpg · 3 B".into(),
                copy: None,
            })
            .unwrap();
        assert_eq!(result.note, "photo (2).jpg · 3 B");
        assert_eq!(fs::read(root.join("photo.jpg")).unwrap(), b"old");
        assert_eq!(fs::read(&result.files[0]).unwrap(), b"new");
        drop(outputs);
        assert!(!dir.exists());
    }
}
