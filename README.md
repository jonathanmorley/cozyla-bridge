# Cozyla Bridge (Rust)

Pulls Cozyla via proven REST API.

## Endpoints

- POST calendar/mobile/queryByTimeRange
- GET mealplan/groceryTab/listGroceryTabs
- GET mealplan/grocery/listTabGroceries

## Build

nix-shell -p cargo rustc pkg-config openssl --run "cargo build --release"

Output: bridge_out.json
