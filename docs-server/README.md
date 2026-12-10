# La documentation site

This directory contains a static TypeScript site for browsing La's public
documentation and running sample SQL in DuckDB-Wasm. The playground creates
the same `CUSTOMER` and `SALES` tables and sample rows as
`docs/tutorial/prepare-sample-database.md`, in each visitor's browser.

## Run locally

```sh
npm install
npm run dev
```

Open the local URL printed by Vite. To create a static production build:

```sh
npm run build
npm run preview
```

The deployable site is in `dist/`. Serve it over HTTPS (or localhost) so the
browser can load WebAssembly and workers. Documentation Markdown is read from
the repository's `docs/` directory at build time; contributor-only pages under
`docs/internal/` are not included in the site navigation.

DuckDB-Wasm is loaded as a browser dependency. Its WASM modules and workers are
included in the build output; query execution and sample data stay client-side.
