use std::collections::BTreeMap;

// Codex can send the bucket name only as the map key. An unnamed window
// would otherwise replace the account's main limit in the same response.
pub(super) fn identify<T>(
    mut limits: BTreeMap<String, Option<T>>,
    id: fn(&mut T) -> &mut Option<String>,
    label: fn(Option<String>) -> Option<String>,
) -> BTreeMap<String, Option<T>> {
    limits.retain(|key, limit| {
        let Some(limit) = limit else { return false };
        let name = id(limit);
        *name = label(name.take().or_else(|| Some(key.clone())));
        name.is_some()
    });
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_windows_keep_their_names_when_the_inner_id_is_missing() {
        let limits = BTreeMap::from([
            ("extra".into(), Some((None, 70))),
            ("primary".into(), Some((Some("codex".into()), 20))),
            ("unavailable".into(), None),
            ("".into(), Some((None, 45))),
        ]);
        let named = identify(
            limits,
            |row| &mut row.0,
            |name| name.filter(|s| !s.is_empty()),
        );
        let rows: Vec<_> = named.into_values().flatten().collect();
        assert_eq!(
            rows,
            [(Some("extra".into()), 70), (Some("codex".into()), 20)]
        );
    }
}
