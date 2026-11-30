//! `ApkToolKit sig-info` — show META-INF signature info.

use crate::error::Result;
use crate::signature;

pub fn run(apk: &str) -> Result<()> {
    let info = signature::inspect_meta_inf(apk)?;
    println!("{}", signature::format_meta_inf_info(&info));
    Ok(())
}
