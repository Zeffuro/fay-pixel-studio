# Community Library

Studio reads the [community catalog](https://github.com/Zeffuro/fay-pixel-community/tree/main/library) when someone chooses **Check for new packs**. The included collection runs offline. Catalog updates can ship independently of Studio.

Follow the [contribution guide](https://github.com/Zeffuro/fay-pixel-community/blob/main/CONTRIBUTING.md) to submit a pack. To verify the published files through Studio's import review, run `cargo test --locked -p fay-pixel-studio review_published_catalog -- --ignored --nocapture`. The test downloads each entry to check it without changing your profiles.

To rebuild the starter collection for review, set `FAY_CATALOG_DIR` to a new directory and run `cargo test --locked -p fay-pixel-studio export_starter_catalog`. This generates the built-in entries only. Preserve any additional contributions when updating the index.
