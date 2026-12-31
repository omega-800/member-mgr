# member-mgr

Minimal HTTP server with a single REST endpoint to add members to a sqlite db.

## usage

Send "SQL insert request" formatted as `application/x-www-form-urlencoded`.

### simple example

```sh
curl http://localhost:1234/submit \
  -H "Content-Type: application/x-www-form-urlencoded" \
  --data "name=igrok&email=dead@moon.com"
```

Will be executed as

```sql
INSERT INTO members (name, email) VALUES ('igrok', 'dead@moon.com');
```

### custom db

If you provide `db_name` as a key, that will be used as the sqlite path.

E.g.

```sh
curl http://localhost:1234/submit \
  -H "Content-Type: application/x-www-form-urlencoded" \
  --data "db_name=vip.db&name=igrok&email=dead@moon.com"
```

will be written to `./vip.db`

### auth

Set `MEMBER_MGR_TOKEN=<your-token>` and `MEMBER_MGR_USE_TOKEN=true` to use Bearer Auth.

```sh
curl http://localhost:1234/submit \
  -H "Content-Type: application/x-www-form-urlencoded" \
  -H 'Authorization: Bearer <token>' \
  --data "name=igrok&email=dead@moon.com"
```

### altcha

Set `MEMBER_MGR_ALTCHA_CONFIG__HMAC_KEY_SECRET`, `MEMBER_MGR_ALTCHA_CONFIG__HMAC_SECRET` and `MEMBER_MGR_ALTCHA_CONFIG__USE_ALTCHA=true` to use altcha PoW. Set the altcha token in the `altchaToken` field.

```sh
curl http://localhost:1234/challenge
# solve your challenge
curl http://localhost:1234/submit \
  -H "Content-Type: application/x-www-form-urlencoded" \
  --data "altchaToken=<your-token>&name=igrok&email=dead@moon.com"
```

html example:

```html
<!doctype html>
<html lang="en">
  <head>
    <script
      async
      defer
      src="https://cdn.jsdelivr.net/gh/altcha-org/altcha/dist/main/altcha.min.js"
      type="module"
    ></script>
  </head>
  <body>
    <form id="signup-form" method="POST" action="http://localhost:6969/submit">
      <input type="email" name="email" />
      <input type="text" name="first_name" />
      <input type="text" name="last_name" />
      <altcha-widget
        challenge="http://localhost:6969/challenge"
        name="altchaToken"
      ></altcha-widget>
      <button type="submit">Sign up</button>
      <p id="signup-form-status"></p>
    </form>
  </body>
</html>
```

## mail

With the `mail` feature, a mail is sent to the `email` field of every submission. Sending is best-effort: if it fails, the member is still saved and the error is logged.

Mail configs live under the `mail_configs` key. Each sub-key is either `default` or a sqlite db name (lowercased) to override the default config for submissions written to that db.

Note: for db names like `members.db`, the `.` may not be settable as an env var name in some shells, so set it in a `.env` file (see the `dotenvy` feature), a service manager, or docker's `-e`.

### from the environment

Nested keys use `__` as the separator:

```sh
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__FROM='you@example.com'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__SUBJECT='Welcome {{name}}'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__BODY_PATH='./welcome.txt'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__SMTP_USERNAME='you@example.com'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__SMTP_PASSWORD='<app-password>'
```

### from a config file

With a file-format feature enabled (e.g. `yaml`), the same thing can be written in a file referenced by `MEMBER_MGR_CONFIG`:

```yaml
mail_configs:
  default:
    from: you@example.com
    subject: "Welcome {{name}}"
    body_path: ./welcome.txt
    smtp_username: you@example.com
    smtp_password: "<app-password>"
```

| key                    | description                                                                                              | default        |
| ---------------------- | -------------------------------------------------------------------------------------------------------- | -------------- |
| `from`                 | sender address (required)                                                                                |                |
| `from_name`            | sender display name                                                                                      |                |
| `subject`              | subject line (required)                                                                                  |                |
| `body_path`            | path to the mail body file (required)                                                                    |                |
| `smtp_host`            | SMTP host                                                                                                | smtp.gmail.com |
| `smtp_port`            | SMTP port                                                                                                | 465            |
| `smtp_username`        | SMTP username, set together with `smtp_password`                                                         |                |
| `smtp_password`        | SMTP password, set together with `smtp_username`                                                         |                |
| `additional_receiver`  | fixed recipient of an additional mail, set together with `additional_subject` and `additional_body_path` |                |
| `additional_subject`   | subject line of the additional mail                                                                      |                |
| `additional_body_path` | path to the additional mail's body file                                                                  |                |

### templating

`subject` and the body file support `{{placeholder}}` substitution with the submitted fields, e.g. `{{name}}` or `{{email}}`.
The `upon` feature enables more complex templating functionality through <https://lib.rs/crates/upon>.

### additional mail

Setting `additional_receiver`, `additional_subject`, and `additional_body_path` together adds a second mail that is always sent to the same fixed recipient (e.g. an administrative notification), using the same sender and SMTP settings as the primary mail:

```sh
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__ADDITIONAL_RECEIVER='admin@example.com'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__ADDITIONAL_SUBJECT='New member: {{name}}'
MEMBER_MGR_MAIL_CONFIGS__DEFAULT__ADDITIONAL_BODY_PATH='./admin.txt'
```

## config

Configuration is read through the `config` crate from (in order of increasing priority): defaults -> optional config file -> `MEMBER_MGR_*` environment variables.

The default build reads environment variables only. To read a config file, enable the corresponding format feature (`yaml`, `json`, `json5`, `toml`, `ini`, or `ron`) and point `MEMBER_MGR_CONFIG` at the file.

The full config scheme can be found in the `docker-compose.yaml` file.

## nix

Run:

```sh
nix run github:omega-800/member-mgr
```

Inside flake:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    member-mgr = {
      url = "github:omega-800/member-mgr";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };
}
```

## docker

Build the image:

```sh
docker build -t member-mgr .
```

Run:

```sh
docker run --rm \
  -p 1234:1234 \
  -e MEMBER_MGR_ADDR=0.0.0.0:1234 \
  -e MEMBER_MGR_TOKEN='secret' \
  member-mgr
```

### features

- altcha
- mail
- dotenvy
- yaml / json / json5 / toml / ini / ron (config file formats)
