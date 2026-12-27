#[cfg(windows)]
pub(crate) const PUBLIC_RELEASES: bool = true;

pub(super) fn numbers(version: &str) -> Result<[u64; 3], &'static str> {
    if !super::valid_version(version) {
        return Err(super::BAD_VERSION);
    }
    let mut parts = version.split('.');
    let mut next = || {
        parts
            .next()
            .unwrap()
            .parse()
            .map_err(|_| super::BAD_VERSION)
    };
    Ok([next()?, next()?, next()?])
}
