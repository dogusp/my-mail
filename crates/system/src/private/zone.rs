//! Windows' "mark of the web": a second stream of the file that names the internet zone.

use std::fs;
use std::io;
use std::path::Path;

/// Zone 3 is the internet. The addresses a browser writes beside it are left out: they would say whose mail it was.
const INTERNET: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

pub(super) fn set(path: &Path) -> io::Result<()> {
    // It would make a file of that name.
    fs::metadata(path)?;
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(stream, INTERNET)
}
