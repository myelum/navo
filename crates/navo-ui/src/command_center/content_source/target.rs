use navo_core::{Location, ProviderPath};

use super::super::Target;

/// The target of a content hit at `relative` below `base`. A hit inside an archive (`member`,
/// its `/`-separated path, which ends `relative`) opens the archive at that member.
pub(super) fn target(
    base: &Location,
    (relative, member): (&str, Option<&str>),
    line: u64,
) -> Option<Target> {
    let path = match member {
        Some(member) => relative.get(..relative.len().checked_sub(member.len() + 1)?)?,
        None => relative,
    };
    Some(Target::Content {
        location: joined(base, path)?,
        line,
        entry: member.map(str::to_owned),
    })
}

fn joined(base: &Location, relative: &str) -> Option<Location> {
    let path = std::path::Path::new(relative);
    if path.is_absolute()
        || relative.as_bytes().get(1) == Some(&b':')
        || relative.starts_with("\\\\")
    {
        return Location::new(relative.replace('\\', std::path::MAIN_SEPARATOR_STR)).ok();
    }
    relative
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .try_fold(base.clone(), |folder, part| {
            folder.join(&ProviderPath::from_text(part)).ok()
        })
}
