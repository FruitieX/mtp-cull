use chrono::NaiveDate;
use clap::{Args, Parser, Subcommand};

/// Fast, safe photo backup and culling
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Lists all devices
    List,

    /// Shows the content of a device
    ListContent(ShowContentArgs),

    #[clap(verbatim_doc_comment)]
    /// Copy files from a device into a directory structure like:
    /// <TARGET_PATH>/{year}/<DATE> <ALBUM_NAME>/{file_name}
    ///
    /// Where:
    /// - <TARGET_PATH>, <DATE> and <ALBUM_NAME> are arguments.
    /// - <TARGET_PATH> is the photo, RAW or video destination for the file type.
    /// - {year} is computed from the <DATE> argument.
    /// - {file_name} is the original filename.
    Copy(CopyArgs),

    /// Opens a GUI
    Ui(UiArgs),
}

#[derive(Args, Debug, Default)]
pub struct UiArgs {
    /// Open a local JPEG folder immediately, without the folder picker.
    #[arg(long)]
    pub source: Option<String>,
    /// Optional separate folder containing corresponding RAW files.
    #[arg(long, requires = "source")]
    pub raw_source: Option<String>,
}

#[derive(Args, Debug)]
pub struct ShowContentArgs {
    /// The device to show the content of, defaults to first device
    #[clap(long, short)]
    pub device: Option<String>,

    /// File path to show the content of, defaults to device root
    #[clap(long, short)]
    pub path: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct CopyArgs {
    /// The MTP device name to copy from, defaults to first device.
    ///
    /// Example: "Samsung Galaxy S10"
    #[clap(long, short)]
    pub device: Option<String>,

    /// File path that will be copied from recursively, ignoring subdirectory structure.
    /// You can find this path from explorer.exe, look at the address bar after the device name.
    /// Repeat to copy from several folders, e.g. a camera app's separate RAW folder.
    ///
    /// Defaults to device root.
    ///
    /// Example: -s "Internal shared storage/DCIM/Camera" -s "Internal shared storage/Pictures/Raw"
    #[clap(long = "source-path", short, verbatim_doc_comment)]
    pub source_paths: Vec<String>,

    /// Date to use for the album directory, defaults to today.
    ///
    /// Example: 2023-12-28
    #[clap(long)]
    pub date: Option<NaiveDate>,

    /// Prefix for path that pictures will be copied to.
    ///
    /// Example: C:/Users/user/Pictures
    #[clap(long, short)]
    pub pictures_path: String,

    /// Prefix for path that videos will be copied to.
    ///
    /// Example: C:/Users/user/Videos
    #[clap(long, short)]
    pub videos_path: String,

    /// Prefix for path that raw files will be copied to.
    ///
    /// Example: X:/Archive/Undeveloped photos
    #[clap(long, short)]
    pub raw_path: String,

    /// "Album name" i.e. directory name that will be created in the target paths.
    /// Automatically prepended by the date. Defaults to just the date.
    ///
    /// Example: "New Years Eve"
    pub album_name: Option<String>,

    /// Continue copying files even if some fail
    #[clap(long, short, default_value = "false")]
    pub keep_going: bool,
}

pub fn parse_args() -> Cli {
    Cli::parse()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_arguments_allow_the_ui_default_and_explicit_commands_still_parse() {
        assert!(Cli::try_parse_from(["mtp-cull"]).unwrap().command.is_none());
        assert!(matches!(
            Cli::try_parse_from(["mtp-cull", "list"]).unwrap().command,
            Some(Commands::List)
        ));
        assert!(matches!(
            Cli::try_parse_from(["mtp-cull", "ui", "--source", "photos"])
                .unwrap()
                .command,
            Some(Commands::Ui(UiArgs {
                source: Some(_),
                ..
            }))
        ));
        assert_eq!(
            Cli::try_parse_from(["mtp-cull", "--help"])
                .unwrap_err()
                .kind(),
            clap::error::ErrorKind::DisplayHelp
        );
        assert!(Cli::try_parse_from(["mtp-cull", "copy"]).is_err());
        let Some(Commands::Copy(copy)) = Cli::try_parse_from([
            "mtp-cull",
            "copy",
            "-s",
            "DCIM/Camera",
            "-s",
            "Pictures/Raw",
            "-p",
            "p",
            "-v",
            "v",
            "-r",
            "r",
        ])
        .unwrap()
        .command
        else {
            panic!("copy did not parse")
        };
        assert_eq!(copy.source_paths, ["DCIM/Camera", "Pictures/Raw"]);
        assert!(Cli::try_parse_from(["mtp-cull", "typo"]).is_err());
    }
}
