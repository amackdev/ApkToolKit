//! `ApkToolKit extract-smali-all` — extract all classes as smali files.

use crate::error::Result;
use crate::smali::{self, Smali};
use std::fs::File;
use std::thread;

/// Extract all classes from an APK/JAR as individual smali files into `output_dir`.
/// Each class is written as `<output_dir>/<package>/<Class>.smali`.
pub fn run(input: &str, output_dir: &str) -> Result<usize> {
    let class_names = smali::list_classes(input)?;

    if class_names.is_empty() {
        return Ok(0);
    }

    let input = input.to_string();
    let output_dir = output_dir.to_string();

    let num_threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, class_names.len());
    let chunk_size = (class_names.len() + num_threads - 1) / num_threads;
    let chunks: Vec<Vec<String>> = class_names.chunks(chunk_size).map(|c| c.to_vec()).collect();

    let handles: Vec<_> = chunks
        .into_iter()
        .map(|chunk| {
            let input = input.clone();
            let output_dir = output_dir.clone();
            thread::spawn(move || -> Result<usize> {
                let file = File::open(&input).map_err(|e| crate::error::Error::Io(e))?;
                let mut apk = crate::apk::Apk::from_file(file)
                    .map_err(|e| crate::error::Error::Other(format!("Failed to open APK: {e}")))?;
                let mut count = 0usize;
                for class_name in &chunk {
                    let smali = Smali::export(&mut apk, class_name)?;

                    let rel_path = class_name.replace('.', "/");
                    let Some(smali_path) = crate::fsutil::safe_join_or_warn("extract-smali-all", std::path::Path::new(&output_dir), &format!("{rel_path}.smali")) else {
                        continue;
                    };

                    if let Some(parent) = smali_path.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| crate::error::Error::Io(e))?;
                    }

                    std::fs::write(&smali_path, smali.text())
                        .map_err(|e| crate::error::Error::Io(e))?;
                    count += 1;
                }
                Ok(count)
            })
        })
        .collect();

    let mut total = 0usize;
    for h in handles {
        let join_result = h.join().map_err(|_| {
            crate::error::Error::Other("thread panic during smali extract".into())
        })?;
        total += join_result?;
    }

    Ok(total)
}
