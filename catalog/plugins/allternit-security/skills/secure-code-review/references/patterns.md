# Risky patterns and safe fixes, by language

Use this as a search list. A match is a lead, not a finding: read the surrounding code and look for a guard before you report it. Detection and fixes only.

## JavaScript and TypeScript
| Grep for | Risk | Safe fix |
|---|---|---|
| `eval(`, `new Function(`, `setTimeout("` | code run from strings | remove; use a parser or a lookup table |
| `child_process.exec(` with built strings | shell injection | `execFile` / `spawn` with an argument array, no `shell: true` |
| `innerHTML`, `dangerouslySetInnerHTML`, `document.write` | XSS | `textContent`, framework escaping, or a sanitizer such as DOMPurify |
| template-literal SQL (`` `SELECT ... ${x}` ``) | SQL injection | placeholders: `db.query("... WHERE id = $1", [id])` |
| `Object.assign(target, req.body)`, deep merge of input | prototype pollution, mass assignment | pick named fields; use a schema validator (zod, joi) |
| `jwt.verify` missing, `algorithms` unset, `jwt.decode` used for auth | forged tokens | verify with a pinned algorithm list and the issuer and audience |
| `cors({ origin: true })` or `*` with credentials | cross-site reads | explicit origin allowlist |
| `res.redirect(req.query.` | open redirect | allow only relative paths or listed hosts |
| `fetch(userUrl)` server side | SSRF | allowlist hosts, block private and link-local ranges, no redirects |
| `Math.random()` for tokens | predictable tokens | `crypto.randomBytes` / `crypto.randomUUID` |

## Python
| Grep for | Risk | Safe fix |
|---|---|---|
| `pickle.load`, `yaml.load(` without SafeLoader, `marshal.load` | code run on load | `yaml.safe_load`, JSON, or signed data |
| `subprocess` with `shell=True`, `os.system` | shell injection | list arguments, `shell=False`, `shlex.quote` only as a last resort |
| f-string or `%` SQL | SQL injection | `cursor.execute(sql, params)` or the ORM's bound parameters |
| `eval(`, `exec(` | code run from strings | `ast.literal_eval` for literals, or a lookup table |
| `requests.get(url, verify=False)` | no TLS check | remove `verify=False`; fix the CA bundle instead |
| `DEBUG = True`, `app.run(debug=True)` | debug console exposed | read from environment, off by default |
| `hashlib.md5/sha1` for passwords | weak hashing | `argon2-cffi`, `bcrypt`, or `hashlib.scrypt` |
| `open(os.path.join(base, user_path))` | path traversal | resolve and check the result is under `base` (`Path.resolve().is_relative_to`) |
| `random` for tokens | predictable | `secrets.token_urlsafe` |

## Go
| Grep for | Risk | Safe fix |
|---|---|---|
| `exec.Command("sh", "-c", ...)` | shell injection | `exec.Command(name, args...)` with fixed name |
| `fmt.Sprintf` inside `db.Query` | SQL injection | `db.Query(q, args...)` placeholders |
| `InsecureSkipVerify: true` | no TLS check | remove; add the CA to the pool |
| `http.ServeFile` / `filepath.Join` with input | path traversal | `filepath.Clean`, then confirm prefix; or `os.Root` / `http.FS` |
| `math/rand` for secrets | predictable | `crypto/rand` |
| `template.HTML(` on input, `text/template` for HTML | XSS | `html/template` and no `template.HTML` on input |
| goroutine closing over a shared map without a lock | data race | mutex or channel |

## Rust
| Grep for | Risk | Safe fix |
|---|---|---|
| `unsafe {` | memory safety | shrink the block, document the invariant, prefer a safe API |
| `.unwrap()` / `.expect(` on input-derived values | remote panic (denial of service) | return `Result`, handle the error |
| `Command::new("sh").arg("-c")` | shell injection | `Command::new(prog).args([...])` |
| `format!` into SQL | SQL injection | `sqlx::query!` or bound parameters |
| `danger_accept_invalid_certs(true)` | no TLS check | remove |
| `as` casts on lengths, unchecked arithmetic in release | overflow | `try_from`, `checked_add` |

## Java and Kotlin
| Grep for | Risk | Safe fix |
|---|---|---|
| `ObjectInputStream.readObject` | unsafe deserialization | JSON with a typed class, or an allowlist filter (`ObjectInputFilter`) |
| `Statement.execute(` with concatenation | SQL injection | `PreparedStatement` |
| `Runtime.getRuntime().exec(` with a string | command injection | array form, fixed program |
| `DocumentBuilderFactory` without disabling DTDs | XXE | set `disallow-doctype-decl` true |
| `MessageDigest.getInstance("MD5"` for passwords | weak hash | bcrypt / Argon2 via Spring Security |
| `@CrossOrigin("*")`, `csrf().disable()` | cross-site abuse | explicit origins; keep CSRF on for cookie sessions |
| `${...}` Log4j-style lookups on old versions | remote code | upgrade the library (see dependency-audit) |

## Swift
| Grep for | Risk | Safe fix |
|---|---|---|
| `NSAllowsArbitraryLoads` in Info.plist | no ATS | remove; allow named exceptions only |
| `UserDefaults` holding tokens or passwords | readable secrets | Keychain with `kSecAttrAccessibleWhenUnlocked` |
| `URLSession` delegate that trusts any `serverTrust` | no TLS check | default handling, or pin a public key |
| `WKWebView` with `javaScriptEnabled` plus loaded user URLs | script injection | allowlist origins, no `evaluateJavaScript` with input |
| `try!`, `as!` on external data | crash | `try?` / `guard let` with error path |
| logging with `print(token)` | secret in logs | drop the line |

Kotlin and Android add: `android:exported="true"` without a permission, `MODE_WORLD_READABLE`, `addJavascriptInterface`, `setAllowFileAccess(true)`, cleartext traffic allowed, and keys in `BuildConfig`. Fix with explicit permissions, private storage, the Keystore, and network security config.

## SQL
- String-built queries anywhere: bind parameters; never quote by hand.
- `GRANT ALL`, application user is the schema owner: create a role with only the table rights the app needs.
- Dynamic `ORDER BY` or table names from input: map input to a fixed allowlist of column names.
- Missing row-level scoping (`WHERE id = ?` with no owner check): add `AND owner_id = ?` or a row-level policy.
- Passwords stored in a column as plain text or fast hash: store an Argon2 or bcrypt hash.

## Shell
| Grep for | Risk | Safe fix |
|---|---|---|
| unquoted `$var`, `$(...)` | word splitting, injection | quote: `"$var"`; use arrays |
| `eval`, `bash -c "$input"` | command injection | avoid; use a case statement on allowed values |
| `curl ... \| sh` | runs unreviewed code | download, check a pinned hash, then run |
| `chmod 777`, `chmod -R` on broad paths | open permissions | `chmod 640` / `750`, narrowest path |
| `mktemp`-less `/tmp/name` | symlink race | `mktemp` and `trap` cleanup |
| missing `set -euo pipefail` | silent failure | add it at the top |
| tokens passed on the command line | visible in process list | read from a file or stdin |

## Any language
Secrets in code (search for `AKIA`, `-----BEGIN`, `password =`, `api_key`, long base64 strings), TODO comments about auth, disabled test-only checks left on, and permissive file modes. Mask what you find to 4 characters.
