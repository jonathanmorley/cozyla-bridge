# Cozyla Bridge (Rust)

Pulls Cozyla calendar (local + google-synced) and meal-plan groceries via the proven REST API.

## Sign-in

Session token is at `/var/lib/hermes/cozyla-bridge/session.env` (600, never committed).

Sign-in is `POST users/cozUsers/signIn` with RSA-PKCS#1 v1.5 encrypted password using the APK's `RSA_Public_Key.pem`.

## Endpoints

- `POST calendar/mobile/queryByTimeRange` — string dates `yyyyMMddTHHmmssZ`, `sorts START_TIME/CREATE_TIME`, `pageSize 200`, `expandCrossDay:true`, `timezone America/New_York`
- `GET mealplan/groceryTab/listGroceryTabs`
- `GET mealplan/grocery/listTabGroceries`

## Build

```bash
nix-shell -p cargo rustc pkg-config openssl --run "cargo build --release && ./target/release/cozyla-bridge"
```

Output: `/var/lib/hermes/cozyla-bridge/bridge_out.json`

## Grocery writes

`cozyla-bridge groceries buy <groceryItemUid>` (or `unbuy`) sets item status
purchased/pending via `POST mealplan/grocery/updateGroceryItem`. Without
`--apply` it is a dry run: method, URL and body are printed, nothing is sent.

## Security

Never commit `session.env`, credentials, or token. `.gitignore` covers it.
