# nanodoc-client

UI-independent L4 NanoDoc API and element-data adapter for the native NanoPDF
fork. It has no GUI or PDF-rendering dependency. HTTP uploads are native-only;
element parsing remains available without the native transport.

Complete block content comes from parsed elements.
Table locations share one logical source containing its HTML/Markdown payload,
sparse cell text/merge coordinates and available column proportions. Reading state
retains no dense grid or empty/covered-cell strings. Complete-table copying expands
only the requested source into temporary rows/spans, joining explicit page parts.

- `IpRegionClient` performs an explicit, credential-free lookup of the current
  egress IP using `https://api.country.is/` (`country` field). `new()` uses a
  five-second deadline; `with_endpoint(url, timeout)` accepts a compatible service
  and a positive deadline up to 60 seconds. Construction does no network I/O.
  `lookup().await` and `lookup_blocking()` return a `LoginSelection` for this attempt:
  `country_code()`, `site()` and `login_method()`. Assigned ISO alpha-2 codes are
  normalized to uppercase; CN selects Domestic/Wechat, every other valid code
  (including HK, MO and TW) selects International/Google. Unknown/reserved codes,
  malformed JSON, HTTP failures, transport failures, timeouts and responses over
  4 KiB return typed `RegionLookupError` values, never a fallback site. The client
  rebuilds its HTTP transport on every lookup to reread system proxies and avoid
  connections from a previous egress route, requires HTTPS except on loopback and disables
  redirects. Run the blocking
  entry on a worker thread; async callers use `lookup().await`.
  It does not change existing accounts, credentials or deployment settings.
  Desktop and automation use this lookup for new login attempts; signed-in accounts
  keep their saved site while it remains one of the configured gateways. All lookup
  tests use loopback HTTP mocks without public network access
  (`cargo test -p nanodoc-client --test login_selection`).
- `NanoDocDesktopLogin` implements first-party browser OAuth with the fixed
  `nanodoc-desktop` client, PKCE S256, state and a temporary loopback callback.
  It exchanges one-time codes at `/oauth/token` and reads the profile at `/web/me`.
  A valid callback immediately receives a browser receipt before either remote
  request finishes. The loopback listener serves matching state/code retries
  during the exchange and for 30 seconds after completion, independently of the
  desktop login object's lifetime; retries never redeem the code again. A receipt
  means only that the response arrived: NanoPDF reports the authentication result,
  and a browser retry shows the final success/failure page. Callback headers may
  arrive in separate packets within the bounded read deadline.
  The authenticated profile's `subject` and canonical gateway produce an opaque
  SHA-256 cache namespace, so the same account reuses results after logout/login.
  Names and tokens never identify OAuth cache entries. Gateways without a subject
  retain a random saved namespace; their fresh logins cannot reuse earlier entries.
  `NanoDocAuth` shares refresh state and passes rotated refresh tokens to a
  `RefreshTokenStore`. Access tokens stay in memory; authenticated parsing retries
  upload, polling and download once after 401. Clients reject a mismatched gateway.
- `NanoDocSettings::access_token` holds a session-only OAuth token (or the account
  gate backed by `NanoDocAuth`) and is redacted from debug output.
  `enhancement_mode()` returns `EnhancementMode::Disabled` or `Enabled` for block
  copying and reading correction; native PDF selection stays active in both states.
  Desktop/tool accounts use browser OAuth.
- Both production gateway addresses are defined in `src/config.rs`: domestic
  `https://nanodoc.paodingai.com/nanodoc/` and international
  `https://nanodoc.ai/nanodoc`. Real-provider/service acceptance remains required
  before production distribution. `NANODOC_API_BASE`
  overrides headless parsing. New desktop and account-tool logins select their
  site through the engine's `NanoDocLoginConfig`. Desktop restoration accepts only
  a current configured gateway after URL normalization; an obsolete deployment's
  saved sign-in is removed locally and requires a new login, without contacting it.
  Headless hosts can supply `NANO_DOC_ACCESS_TOKEN` or use the account tool's
  browser OAuth flow. Access tokens stay in memory and are never returned by tools.
- `NanoDocClient::parse_snapshot` uploads an immutable 1 byte–200 MiB snapshot as
  multipart `file` to `/web/parse`, polls its owned job and reads a bounded ZIP.
  OAuth retries use the same file-only multipart contract. HTTPS uses OS trust,
  redirects are disabled, and errors never echo credentials/server secrets.
- `SelectionDocument` decodes complete blocks (type, page locations, element text)
  and shared logical table sources, plus page correction. Traversal, retained
  memory and geometry are bounded; malformed data returns classified errors.
  The 4096-row/32768-slot/8 MiB limits apply to a requested table copy, not all
  tables in the document. Oversized copies fail without truncation or discarding
  usable reading data.
- `NanoDocCache` retains block results/tasks by snapshot/account/gateway.
  Identities start with `blocks-v1-`; account login storage stays
  separate. Per-key worker/file locks coalesce tabs/processes. Current receipts
  survive result eviction; clear removes both results and receipts, and explicit force parse replaces the current task.
- `ParseProgress` reports preparation, upload, parsing and download to callers.
  Upload/result requests allow ten minutes; polling/results share an hour deadline.
  The account, transport and cache remain UI-independent and opt-in.

See [the current NanoDoc contract](../../docs/nanodoc-selection.md) for full limits,
headless behavior, clipboard formats, testing and deployment acceptance.
