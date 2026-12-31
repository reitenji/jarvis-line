// The shared crates can ship on different schedules.
pub fn platform_version(platform: &str) -> Option<&'static str> {
    include_str!("versions.txt")
        .lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(os, version)| (os == platform).then_some(version))
}
