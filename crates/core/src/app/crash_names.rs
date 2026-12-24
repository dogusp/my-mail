//! What the number in a crash's note means on this system.

#[cfg(unix)]
#[path = "crash_names/unix.rs"]
mod here;
#[cfg(windows)]
#[path = "crash_names/windows.rs"]
mod here;

pub(super) use here::KNOWN;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_has_one_name() {
        for (at, (number, name)) in KNOWN.iter().enumerate() {
            let others = &KNOWN[at + 1..];
            assert!(others.iter().all(|(other, _)| other != number), "{name}");
        }
    }
}
