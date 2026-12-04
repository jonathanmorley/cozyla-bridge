# Cozyla Bridge (Rust)

Pulls Cozyla calendar (local + google-synced) and meal-plan groceries via the proven REST API.

## Sign-in

Session token is at `/var/lib/hermes/cozyla-bridge/session.env` (600, never committed).

Sign-in is `POST users/cozUsers/signIn` with RSA-PKCS#1 v1.5 encrypted password using the APK's `RSA_Public_Key.pem`.

## Endpoints

- `POST calendar/mobile/queryByTimeRange` — string dates `yyyyMMddTHHmmssZ`, `sorts START_TIME/CREATE_TIME`, `pageSize 200`, `expandCrossDay:true`, `timezone America/New_York`
- `GET mealplan/groceryTab/listGroceryTabs`
- `GET mealplan/grocery/listTabGroceries`

## Run and build with Nix

```bash
nix run github:jonathanmorley/cozyla-bridge -- chores --json
nix build github:jonathanmorley/cozyla-bridge
```

The session file defaults to `/var/lib/hermes/cozyla-bridge/session.env` for the
existing hermes install. Set `COZYLA_BRIDGE_DIR` to a directory holding your own
600 `session.env` to run a packaged build elsewhere; `bridge_out.json` is written
there too. Never commit that directory.

Development build:

```bash
nix develop -c cargo build --release
```

## Security

Never commit `session.env`, credentials, or token. `.gitignore` covers it.
