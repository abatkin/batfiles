/// Give the sorted names of the fixture repositories with a manifest to the macro `$take`. Each has
/// one in both formats, under `tests/fixtures` and `tests/fixtures-native`.
macro_rules! every_fixture {
    ($take:ident) => {
        $take![
            "alpha",
            "beta",
            "clonelist",
            "cloning",
            "composed",
            "corporate",
            "fetching",
            "inclusion",
            "leaf",
        ]
    };
}
