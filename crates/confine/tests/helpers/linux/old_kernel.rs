//! Becomes the prisoner after some system calls were taken away, as on a kernel that does not have them or a
//! container that forbids them.
//!
//! Nothing can be said to a helper before it runs, so it is told by the name it is started under (a link):
//! `without-<error>-<number>-<number>…`.

use std::os::unix::process::CommandExt;
use std::path::Path;

use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};

pub(crate) fn main() {
    let name = std::env::args().next().unwrap();
    let name = Path::new(&name).file_name().unwrap().to_str().unwrap();
    let mut numbers = name
        .strip_prefix("without-")
        .unwrap()
        .split('-')
        .map(|number| number.parse::<i64>().unwrap());
    let error = u32::try_from(numbers.next().unwrap()).unwrap();
    let filter: BpfProgram = SeccompFilter::new(
        numbers.map(|number| (number, Vec::new())).collect(),
        SeccompAction::Allow,
        SeccompAction::Errno(error),
        std::env::consts::ARCH.try_into().unwrap(),
    )
    .unwrap()
    .try_into()
    .unwrap();
    seccompiler::apply_filter(&filter).unwrap();
    let prisoner = std::env::current_exe()
        .unwrap()
        .with_file_name("confine-test-prisoner");
    // It returns only if it fails.
    let error = std::process::Command::new(prisoner).exec();
    std::process::exit(error.raw_os_error().unwrap_or(1));
}
