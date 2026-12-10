# Documentation requirements

La's public documentation is the official language documentation. Organize it
using the Diátaxis categories at the top level: `tutorial/`, `how-to/`,
`explanation/`, and `reference/`. Contributor and project-operation material
belongs in `internal/`.

## Tutorials

- Write for language learners, including novices and people who want to get a
  small result working.
- Teach the language by doing a meaningful language task. Do not turn a
  language tutorial into instructions for building or running this repository.
- Keep steps concrete, small, verifiable, and narrowly focused on the goal.
- Show expected language artifacts or results early. Keep explanations brief
  and link to reference/explanation pages for detail.
- Do not include operating-system setup, project build steps, backend build
  profiles, or bundled-backend choices.

## Public documentation

- Avoid environment-specific setup commands in public documentation.
- Put repository development, build, and maintenance instructions in
  `internal/`.
- Keep the four public Diátaxis categories language-focused and link their
  pages from `docs/index.md`.
