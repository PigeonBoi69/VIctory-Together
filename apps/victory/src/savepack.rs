//! `victory saves ...`: the save packs of `victory_mp::savepack` from a terminal.

use std::path::Path;

use anyhow::{Result, bail};
pub use victory_mp::savepack::*;

/// `victory saves where|backup FILE [NOTE]|info FILE|load FILE`, for scripts and
/// other launchers. The data folder is the one a run would use (`VICTORY_DATA_DIR`,
/// `victory.toml`, the default); what a load replaces goes to `<data>\..\backups`.
pub fn cli(args: &[String]) -> Result<()> {
    let data = victory_core::Config::load()?.data_dir;
    let (title, saves) = saves_dir(&data);
    let backups = data
        .parent()
        .map_or_else(|| data.join("backups"), |p| p.join("backups"));
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["where"] => println!("{}", saves.display()),
        ["backup", out, note @ ..] => {
            let info = export(&title, &saves, Path::new(out), &note.join(" "))?;
            println!(
                "{} files ({} KB) of {title} packed into {out}",
                info.files,
                info.bytes / 1024
            );
        }
        ["info", pack] => {
            let (info, _) = read(Path::new(pack))?;
            println!(
                "title {}  made {}  files {}  ({} KB)  note: {}",
                info.title,
                info.made,
                info.files,
                info.bytes / 1024,
                info.note
            );
        }
        ["load", pack] => {
            let done = import(Path::new(pack), &data, &backups)?;
            println!(
                "{} files loaded into {}",
                done.info.files,
                data.join(&done.info.title).join("saves").display()
            );
            if let Some(b) = done.backup {
                println!("the saves it replaced: {}", b.display());
            }
            if let Some((from, to)) = done.moved_user {
                println!("(its player folder {from} was put in this PC's, {to})");
            }
        }
        _ => bail!("usage: victory saves where | backup FILE [NOTE] | info FILE | load FILE"),
    }
    Ok(())
}

