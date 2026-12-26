# 0014. Web foundation

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

0001 chose Axum, Askama and HTMX, and 0003 set the layout. Nothing is
served yet. This ADR decides how every page is built, using an accounts
page as the first one. Uploading a bank file and viewing transactions
come next and must fit.

The app holds real financial data on a home PC. Any website open in a
browser there can send requests to it.

## Options considered

**Askama with Axum** (Askama no longer has its own integration)

- **`askama_web`**: a derive makes templates into responses, but render
  errors bypass our error type.
- **A small `render` function**: one crate less.

**What handlers get**

- **The pool as state**: must change when anything else is shared.
- **An `AppState` struct**.
- **An extractor that provides a connection or transaction**: less code,
  but takes the write lock before the form is validated.

**Form input**

- **Deserialize into domain types**: stops at the first error, and what
  was typed is lost.
- **A struct of strings, parsed into domain types**.

**HTMX**

- **`hx-boost` on everything**: replaces browser navigation for little
  gain.
- **Fragments**: small responses, but handlers need two code paths.
- **Full pages, from which htmx takes one element**.

htmx 2 is still npm's `latest`. htmx 4 is stable, swaps in error
responses, and doesn't store pages in the browser by default.

**Static files**

- **Read from disk**: editable while running, but more to deploy.
- **`rust-embed`**: worth it for many files.
- **`include_str!`**: enough for two.

**Styling**

- **A classless framework**: a second file to track.
- **Tailwind's standalone CLI**: a build step.
- **One handwritten stylesheet**.

**Address**

- **Configurable**: one setting away from exposing the data.
- **127.0.0.1 only**.

**Posts from other websites (CSRF)**

- **A token in each form**: needs sessions or cookies, and every form
  must include it.
- **`Sec-Fetch-Site` and `Origin` headers**: browsers send them, and
  `tower-http` checks them.

**Settings**

- **A TOML file**: better for many settings.
- **Environment variables**.

**Testing routes**

- **A server on a real port**: slower, and needs an HTTP client.
- **`axum-test`**: convenient, one more crate.
- **Calling the router with tower's `oneshot`**.

## Decision

### Structure

- `web.rs` has `AppState`, `router` and the middleware. `web/error.rs`
  has `web::Error` and `render`. `web/host.rs` has the host check.
- Each feature's `routes.rs` has a `router()` that `web::router` merges.
- `AppState` holds the pool. Handlers read with `pool.acquire()` and
  write with `db::begin_write` (0008), after validating the input.
- GET requests never change data.

### Errors

- Handlers return `Result<_, web::Error>`. `NotFound` is 404,
  `Forbidden` is 403, `Conflict` is 409 and `Internal` is 500.
- `db::Error` converts to it. `Corrupt` and `Database` become
  `Internal`, which is logged in full and shown without details.
- Rule violations are not `web::Error`s. The handler matches them and
  shows them on the form. A feature error, such as `SaveError`, is
  matched in that feature's `routes.rs`.
- A panic, such as `Money` overflow (0002), becomes `Internal`.

### Forms

- A form is a struct of `String`s. Its `parse` returns the domain type
  or a message for every bad field.
- A rejected form is the full page with status 422, the typed values
  and the messages. A successful POST redirects with 303.

### Pages and HTMX

- Every handler returns a full page and works without JavaScript.
- Every page, including errors, has `<main id="main">`. The `<body>`
  tells htmx to take `#main` from a response and replace `#main` with
  it. A form opts in with `hx-post`. Links are ordinary links.
- A handler may return a fragment later if a full page is too slow.
- htmx 4.0.2 is committed to `static/` and served by the app.
- Templates and static files are compiled into the binary. CSS is one
  handwritten file.

### Security

- The app listens on 127.0.0.1 only. The port is configurable.
- There is no login. Listening on any other address needs one first,
  in a new ADR.
- Requests whose `Host` isn't `localhost` or `127.0.0.1` are refused.
  This stops DNS rebinding, which the CSRF check can't see.
- `tower-http`'s `CsrfLayer` refuses posts from other origins.
- Every response has a Content Security Policy that allows only the
  app's own files and no framing, plus `nosniff` and
  `Cache-Control: no-store`. Inline scripts and styles don't work.

### Running

- `Config` reads `PATINA_DATABASE`, `PATINA_PORT` (default 7284) and
  `PATINA_LOG` (default `info`). A bad value stops startup.
- Logs go to stderr through `tracing`. Each request has a span with its
  method and address, so errors show where they happened.
- The port is opened before the database, so a second copy stops
  before it can migrate anything.
- Ctrl+C finishes current requests, then closes the pool.
- `main.rs` uses `anyhow` and prints the full cause of a failure. The
  library keeps typed errors.

### Tests

- Route tests are in `tests/<feature>_routes.rs` and `tests/web.rs`.
  They use `#[sqlx::test]` and call the whole router with `oneshot`,
  so the middleware is tested too. Helpers are in `tests/common/mod.rs`.

### Changes to earlier ADRs

- **0003:** `web.rs` has submodules in `web/`.
- **0005:** an enum shown to the user has a `label()` in its model,
  separate from the stored `as_str()`.

## Consequences

- A new page needs a route, a template and a form struct. Errors,
  security and htmx come from the foundation.
- An upload fits: a multipart form with the same `hx-post`, and
  `BadRows` shown on the rejected page. Axum limits request bodies to
  2 MB.
- Anyone who can use this PC can open Patina, including other user
  accounts. Phones and other PCs can't.
- Requests with neither `Sec-Fetch-Site` nor `Origin` are allowed.
  Scripts such as curl send neither; current browsers send at least
  one on a POST.
- Every htmx response is a full page. That costs little on one PC.
- If the app isn't running, an htmx form does nothing visible. What was
  typed stays in place.
- Changing CSS or a template needs a rebuild.
- Logged addresses include query strings, so a search page would put
  search text in the log.
- Running as a service, and stopping on signals other than Ctrl+C, is
  left for a deployment ADR.
- Crates added: `anyhow`, `askama`, `axum`, `serde`, `tower-http`,
  `tracing`, `tracing-subscriber`, and `tower` for tests.
