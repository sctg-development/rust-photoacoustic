# Third-party code in this folder

This page is under the SCTG Development Non-Commercial License v2.0, except for the parts
below. They keep their own license, whatever the header of the project says.

| Files | Origin | License |
|---|---|---|
| `src/httpsnippet.ts`, `src/targets/`, `src/helpers/`, `src/fixtures/` | [httpsnippet](https://github.com/Kong/httpsnippet), Kong Inc. | [Apache 2.0](licenses/httpsnippet-Apache-2.0.txt) |
| `src/openapi-to-har.ts`, `src/openapi-snippets.ts` | [openapi-snippet](https://github.com/ErikWittern/openapi-snippet), Erik Wittern | [MIT](licenses/openapi-snippet-MIT.txt) |
| `src/helpers/form-data.ts` | [node-fetch](https://github.com/node-fetch/node-fetch), Node Fetch Team | MIT, text in the file |

These files were modified: conversion to TypeScript, and removal of what needs Node.js so
that they run in a browser.

`openapi3.ts` is generated from the API of this project:

```sh
npx openapi-typescript@7 public/openapi.json -o openapi3.ts
```
