use anyhow::{bail, Context, Result};
use chrono::{Datelike, DateTime, NaiveDate, TimeZone, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::exit;
use std::env;
use std::fs;
use std::path::PathBuf;

const BRIDGE_DIR: &str = "/var/lib/hermes/cozyla-bridge";

fn load_session(path: &str) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        if let Some((k, v)) = line.split_once('=') { map.insert(k.trim().to_string(), v.trim().to_string()); }
    }
    Ok(map)
}

fn headers(token: &str) -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert("timeZoneId", "America/New_York".parse().unwrap());
    h.insert("accept-language", "en".parse().unwrap());
    h.insert("version", "1.0.0".parse().unwrap());
    h.insert("Content-Type", "application/json".parse().unwrap());
    h.insert("Authorization", token.parse().unwrap());
    h
}

fn fmt(dt: DateTime<Utc>) -> String { dt.format("%Y%m%dT%H%M%SZ").to_string() }

/// Eastern date (yyyy-MM-dd). VM clock is America/Chicago; Eastern = Central +1h
/// always (shared DST transitions), so this is safe regardless of the UTC clock.
fn eastern_today() -> String {
    (chrono::Local::now() + chrono::Duration::hours(1)).format("%Y-%m-%d").to_string()
}

/// One POST helper. Returns the raw JSON envelope; non-zero `code` is a warning,
/// a 503 is a bail (edge rate limit). 401-style auth errors tell the caller to
/// re-run set-session.sh rather than being silently swallowed.
fn read(client: &reqwest::blocking::Client, base: &str, token: &str, path: &str, body: Value) -> Result<Value> {
    let mut req = client.post(format!("{}{}", base, path)).headers(headers(token));
    if !body.is_null() { req = req.json(&body); }
    let resp = req.send().with_context(|| format!("POST {}", path))?;
    let status = resp.status();
    let text = resp.text().with_context(|| format!("reading {}", path))?;
    if status.as_u16() == 503 {
        anyhow::bail!("503 on {} — edge rate-limit/cooldown; retry later", path);
    }
    if status.as_u16() == 401 {
        anyhow::bail!("401 on {} — token expired; re-run set-session.sh in {} before retrying", path, BRIDGE_DIR);
    }
    let v: Value = serde_json::from_str(&text).with_context(|| format!("parse {}: {}", path, &text[..text.len().min(120)]))?;
    let code = v.get("code").and_then(|c| c.as_str()).map(|s| s.to_string()).or(v.get("code").and_then(|c| c.as_i64()).map(|i| i.to_string())).unwrap_or_default();
    if code != "0" {
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("?");
        eprintln!("warn: {} -> code {} {}", path, code, msg);
    }
    Ok(v)
}

fn read_get(client: &reqwest::blocking::Client, base: &str, token: &str, path: &str) -> Result<Value> {
    let resp = client.get(format!("{}{}", base, path)).headers(headers(token)).send().with_context(|| format!("GET {}", path))?;
    let status = resp.status();
    let text = resp.text().with_context(|| format!("reading {}", path))?;
    if status.as_u16() == 503 { anyhow::bail!("503 on {} — edge rate-limit/cooldown", path); }
    if status.as_u16() == 401 { anyhow::bail!("401 on {} — token expired; re-run set-session.sh", path); }
    Ok(serde_json::from_str(&text).with_context(|| format!("parse {}: {}", path, &text[..text.len().min(120)]))?)
}

fn pull_chores(client: &reqwest::blocking::Client, base: &str, token: &str, device_uid: &str) -> Result<Value> {
    let day = eastern_today();
    let mut chores = serde_json::Map::new();
    chores.insert("selectDay".into(), json!(day));
    chores.insert("myChores".into(), read(client, base, token, "rewards/chores/myChoresV1", json!({"deviceUid": device_uid}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("choreDaily".into(), read(client, base, token, "rewards/chores/mobileChoreDailyView/v2", json!({"deviceUid": device_uid, "selectDay": day}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("familySummary".into(), read(client, base, token, "rewards/familyView/selectChoresRoutineStarsNumInfo/v2", json!({"deviceUid": device_uid, "selectDay": day}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("routineRecordsToday".into(), read(client, base, token, "rewards/routineUserRecord/getRoutineRecordByDay/v1", json!({"deviceUid": device_uid, "selectDay": day}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("routines".into(), read(client, base, token, "rewards/routineUser/getRoutineList/v2", json!({}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("todos".into(), read(client, base, token, "rewards/todosInfo/list", json!({}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("todoLists".into(), read(client, base, token, "rewards/todosList/list", json!({}))?.get("result").cloned().unwrap_or(json!([])));
    chores.insert("rewardHistory".into(), read(client, base, token, "rewards/rewards/getRecord", json!({}))?.get("result").cloned().unwrap_or(json!([])));
    Ok(json!(chores))
}

fn query_events(
    client: &reqwest::blocking::Client,
    base: &str,
    token: &str,
    device_uid: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Value> {
    let body = json!({
        "deviceUid": device_uid,
        "loginClient": "APP",
        "queryStartTimeUtc": fmt(start),
        "queryEndTimeUtc": fmt(end),
        "pageNum": 1,
        "pageSize": 200,
        "sorts": [{"field":"START_TIME","order":"ASC"},{"field":"CREATE_TIME","order":"ASC"}],
        "timezone": "America/New_York",
        "expandCrossDay": true,
    });
    let j = read(client, base, token, "calendar/mobile/queryByTimeRange", body)?;
    Ok(j.get("result").cloned().unwrap_or(json!({})))
}

fn parse_date(s: &str, what: &str) -> Result<DateTime<Utc>> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .with_context(|| format!("bad {} date {:?}: want YYYY-MM-DD", what, s))?;
    Ok(Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap()))
}

/// Print the events map the same TSV way the legacy run does, with a count line.
fn print_events(result: &Value) -> usize {
    let mut total = 0usize;
    if let Some(map) = result.as_object() {
        let mut days: Vec<&String> = map.keys().collect();
        days.sort();
        for day in days {
            let evs = map.get(day).and_then(|v| v.as_array()).cloned().unwrap_or_default();
            for e in &evs {
                total += 1;
                println!("{} {} {} | {} | {}",
                    day,
                    e.get("dtStart").and_then(|v| v.as_str()).unwrap_or(""),
                    e.get("summary").and_then(|v| v.as_str()).unwrap_or(""),
                    e.get("calendarSource").and_then(|v| v.as_str()).unwrap_or(""),
                    e.get("tzId").and_then(|v| v.as_str()).unwrap_or(""));
            }
        }
    }
    println!("total: {}", total);
    total
}

fn tabs_list(client: &reqwest::blocking::Client, base: &str, token: &str, device_uid: &str) -> Result<Vec<Value>> {
    let q = format!("mealplan/groceryTab/listGroceryTabs?deviceUid={}&loginClient=APP", device_uid);
    let tabs = read_get(client, base, token, &q)?;
    Ok(tabs.get("result").and_then(|r| r.get("list")).and_then(|l| l.as_array()).cloned().unwrap_or_default())
}

fn tab_groceries(
    client: &reqwest::blocking::Client,
    base: &str,
    token: &str,
    device_uid: &str,
    tid: i64,
) -> Result<Value> {
    let url = format!("mealplan/grocery/listTabGroceries?deviceUid={}&loginClient=APP&groceryTabId={}", device_uid, tid);
    let g = read_get(client, base, token, &url)?;
    Ok(g.get("result").and_then(|r| r.get("list")).cloned().unwrap_or(json!([])))
}

fn copy(args: &[String], flag: &str) -> Option<String> {
    for w in args.windows(2) { if &w[0] == flag { return Some(w[1].clone()); } }
    None
}

const GROCERY_WRITE_PATH: &str = "mealplan/grocery/updateGroceryItem";

/// Exact body for the grocery-item status write. Key order matches the proven
/// wire format (decompiled client): deviceUid, groceryItemUid, status, loginClient.
/// serde_json is built with preserve_order so json! keeps insertion order.
fn grocery_write_body(device_uid: &str, grocery_item_uid: &str, status: &str) -> Value {
    json!({"deviceUid": device_uid, "groceryItemUid": grocery_item_uid, "status": status, "loginClient": "APP"})
}

/// One write. client=None is the dry-run path: with no client, no HTTP call is
/// physically possible — the method/URL/body are printed and we return.
fn grocery_write(
    client: Option<&reqwest::blocking::Client>,
    base: &str,
    token: &str,
    device_uid: &str,
    grocery_item_uid: &str,
    status: &str,
) -> Result<Value> {
    let body = grocery_write_body(device_uid, grocery_item_uid, status);
    let url = format!("{}{}", base, GROCERY_WRITE_PATH);
    let Some(client) = client else {
        println!("DRY-RUN (add --apply to send)");
        println!("  POST {}", url);
        println!("  body: {}", serde_json::to_string(&body)?);
        return Ok(body);
    };
    let resp = client.post(&url).headers(headers(token)).json(&body).send()
        .with_context(|| format!("POST {}", GROCERY_WRITE_PATH))?;
    let http = resp.status();
    let text = resp.text().with_context(|| format!("reading {}", GROCERY_WRITE_PATH))?;
    if http.as_u16() == 503 {
        anyhow::bail!("503 on {} — edge rate-limit/cooldown; retry later", GROCERY_WRITE_PATH);
    }
    if http.as_u16() == 401 {
        anyhow::bail!("401 on {} — token expired; re-run set-session.sh in {} before retrying", GROCERY_WRITE_PATH, BRIDGE_DIR);
    }
    let v: Value = serde_json::from_str(&text).with_context(|| format!("parse {}: {}", GROCERY_WRITE_PATH, &text[..text.len().min(120)]))?;
    let code = v.get("code").and_then(|c| c.as_str()).map(|s| s.to_string())
        .or(v.get("code").and_then(|c| c.as_i64()).map(|i| i.to_string())).unwrap_or_default();
    if code == "101" {
        anyhow::bail!("{} -> code 101: token expired; re-run set-session.sh in {}", GROCERY_WRITE_PATH, BRIDGE_DIR);
    }
    if code != "0" {
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("?");
        anyhow::bail!("{} -> code {} {}", GROCERY_WRITE_PATH, code, msg);
    }
    println!("updated item {}: status now {}", grocery_item_uid, status);
    if let Some(data) = v.get("data") {
        println!("  content: {}", data.get("content").and_then(|c| c.as_str()).unwrap_or(""));
        println!("  lastUpdateTime: {}", data.get("lastUpdateTime").and_then(|c| c.as_str()).unwrap_or(""));
    }
    Ok(v)
}

/// Normalize grocery items for CLI output so every item always exposes exactly
/// groceryItemUid, name, tabName and status (Daisy needs names -> uids).
/// Raw API fields are appended after the normalized keys.
fn normalize_grocery_items(items: &[Value], tab_name: &str) -> Vec<Value> {
    items.iter().map(|it| {
        let mut o = json!({
            "groceryItemUid": it.get("groceryItemUid").cloned().unwrap_or(Value::Null),
            "name": it.get("groceryName").or_else(|| it.get("name")).cloned().unwrap_or(Value::Null),
            "tabName": tab_name,
            "status": it.get("status").cloned().unwrap_or(Value::Null),
        });
        if let (Some(dst), Some(src)) = (o.as_object_mut(), it.as_object()) {
            for (k, v) in src { if !dst.contains_key(k) { dst.insert(k.clone(), v.clone()); } }
        }
        o
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_body_exact_key_order_and_values() {
        assert_eq!(serde_json::to_string(&grocery_write_body("dev-1", "item-1", "purchased")).unwrap(),
            r#"{"deviceUid":"dev-1","groceryItemUid":"item-1","status":"purchased","loginClient":"APP"}"#);
        assert_eq!(serde_json::to_string(&grocery_write_body("dev-1", "item-2", "pending")).unwrap(),
            r#"{"deviceUid":"dev-1","groceryItemUid":"item-2","status":"pending","loginClient":"APP"}"#);
    }

    #[test]
    fn login_client_is_always_app() {
        let s = serde_json::to_string(&grocery_write_body("d", "u", "purchased")).unwrap();
        assert!(s.ends_with(r#""loginClient":"APP"}"#));
        assert!(s.contains(r#""loginClient":"APP""#));
        assert_eq!(s.matches("loginClient").count(), 1);
    }

    #[test]
    fn write_url_is_the_proven_endpoint() {
        assert_eq!(GROCERY_WRITE_PATH, "mealplan/grocery/updateGroceryItem");
    }

    #[test]
    fn dry_run_makes_no_http_call() {
        // client=None: network reachability is irrelevant, nothing can be sent.
        let v = grocery_write(None, "http://127.0.0.1:1/", "raw-token", "dev", "uid-1", "purchased")
            .expect("dry run must succeed without any HTTP call");
        assert!(serde_json::to_string(&v).unwrap().contains(r#""groceryItemUid":"uid-1""#));
    }

    #[test]
    fn normalize_exposes_uid_name_tab_status() {
        let items = vec![json!({"groceryName": "Milk", "status": "pending", "groceryItemUid": "u-9"})];
        let out = normalize_grocery_items(&items, "Aldi");
        let o = &out[0];
        assert_eq!(o.get("groceryItemUid").and_then(|v| v.as_str()), Some("u-9"));
        assert_eq!(o.get("name").and_then(|v| v.as_str()), Some("Milk"));
        assert_eq!(o.get("tabName").and_then(|v| v.as_str()), Some("Aldi"));
        assert_eq!(o.get("status").and_then(|v| v.as_str()), Some("pending"));
    }

    #[test]
    fn normalize_keeps_raw_fields_after_normalized_ones() {
        let items = vec![json!({"mealList": [1, 2]})];
        let out = serde_json::to_string(&normalize_grocery_items(&items, "Aldi")).unwrap();
        assert!(out.find("mealList").unwrap() > out.find("status").unwrap(), "raw fields after normalized keys");
    }
}

fn usage() -> ! {
    eprintln!("usage:
  cozyla-bridge                         full pull (events -1d..+14d, groceries, chores) -> bridge_out.json
  cozyla-bridge calendar [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--json]
                                        events; defaults to the full-run window
  cozyla-bridge groceries [TAB-NAME] [--json]
                                        grocery tabs (all, or one) with items
                                        (every item: groceryItemUid | name | status)
  cozyla-bridge groceries buy <groceryItemUid> [--apply]
                                        set status purchased; dry-run without --apply
  cozyla-bridge groceries unbuy <groceryItemUid> [--apply]
                                        set status pending; dry-run without --apply
  cozyla-bridge chores [--json]         chore/routine/reward state for today (Eastern)");
    exit(2);
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    let session_path = PathBuf::from(BRIDGE_DIR).join("session.env");
    let env = load_session(session_path.to_str().unwrap())?;
    if !env.contains_key("TOKEN") { bail!("missing TOKEN in session.env"); }
    let token = env.get("TOKEN").cloned().unwrap();
    let base = env.get("BASE_URL").cloned().unwrap_or_else(|| "https://api.cozylacal.com/cal-server/".into());
    let device_uid = env.get("DEVICE_UID").cloned().unwrap_or_default();
    let client = reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(30)).build()?;

    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("full");
    let json_out = args.iter().any(|a| a == "--json");

    match cmd {
        "full" => {
            let mut legacy: Vec<String> = vec!["cozyla-bridge".into()];
            legacy.extend(args.iter().skip(1).cloned());
            run_full(&client, &base, &token, &device_uid, &legacy)
        }
        "calendar" => {
            let end_or = || {
                let now = Utc::now();
                Utc.with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0).unwrap()
            };
            let from = match copy(&args, "--from") {
                Some(s) => parse_date(&s, "--from")?,
                None => end_or() - chrono::Duration::days(1),
            };
            let to = match copy(&args, "--to") {
                Some(s) => parse_date(&s, "--to")?,
                None => end_or() + chrono::Duration::days(14),
            };
            let result = query_events(&client, &base, &token, &device_uid, from, to)?;
            if json_out { println!("{}", serde_json::to_string_pretty(&result)?); }
            else { print_events(&result); }
            Ok(())
        }
        "groceries" => {
            let rest: Vec<&String> = args.iter().skip(2).collect();
            let sub = rest.first().map(|s| s.as_str()).unwrap_or("");
            let uid = rest.get(1)
                .map(|s| s.as_str())
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .unwrap_or("");
            let status = if sub == "buy" { "purchased" } else { "pending" };
            match if sub == "buy" || sub == "unbuy" { sub } else { "" } {
                "buy" | "unbuy" => {
                    if uid.is_empty() {
                        bail!("usage: cozyla-bridge groceries {} <groceryItemUid> [--apply]", sub);
                    }
                    let apply = rest.iter().any(|a| a.as_str() == "--apply");
                    let client_opt = if apply { Some(&client) } else { None };
                    grocery_write(client_opt, &base, &token, &device_uid, uid, status)?;
                    if !apply {
                        eprintln!("no --apply: nothing was sent (dry run)");
                    }
                    Ok(())
                }
                "" => {
                    let tab = rest.first().filter(|a| !a.starts_with("--")).map(|s| s.as_str());
                    let tab_list = tabs_list(&client, &base, &token, &device_uid)?;
                    let mut out: serde_json::Map<String, Value> = serde_json::Map::new();
                    for t in &tab_list {
                        let tid = t.get("groceryTabId").and_then(|v| v.as_i64()).unwrap_or(0);
                        let name = t.get("tabName").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if let Some(want) = tab {
                            if !name.eq_ignore_ascii_case(want) { continue; }
                        }
                        let items = tab_groceries(&client, &base, &token, &device_uid, tid)?;
                        let norm = Value::Array(normalize_grocery_items(items.as_array().map(|a| a.as_slice()).unwrap_or(&[]), &name));
                    out.insert(name, norm);
                    }
                    if json_out {
                        println!("{}", serde_json::to_string_pretty(&out)?);
                    } else {
                        let keys: Vec<&String> = out.keys().collect();
                        for name in keys {
                            let items = out.get(name).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                            let pending = items.iter().filter(|it| it.get("status").and_then(|s| s.as_str()) == Some("pending")).count();
                            let purchased = items.iter().filter(|it| it.get("status").and_then(|s| s.as_str()) == Some("purchased")).count();
                            println!("{}: {} items ({} pending, {} purchased)", name, items.len(), pending, purchased);
                            for it in &items {
                                println!("  {} | {} | {}",
                                    it.get("groceryItemUid").and_then(|v| v.as_str()).unwrap_or(""),
                                    it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                                    it.get("status").and_then(|v| v.as_str()).unwrap_or(""));
                            }
                        }
                    }
                    Ok(())
                }
                other => {
                    bail!("unknown groceries subcommand: {:?} — want a TAB-NAME, or buy/unbuy <groceryItemUid>", other);
                }
            }
        }
        "chores" => {
            let chores = pull_chores(&client, &base, &token, &device_uid)?;
            if json_out { println!("{}", serde_json::to_string_pretty(&chores)?); }
            else {
                println!("selectDay: {}", chores.get("selectDay").and_then(|v| v.as_str()).unwrap_or("?"));
                let summary = chores.get("familySummary").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                for m in &summary {
                    println!("  {} : chores {}/{}, todos {}/{}, stars {}",
                        m.get("memberName").or(m.get("memberUid")).and_then(|v| v.as_str()).unwrap_or("?"),
                        m.get("choresCheckNum").and_then(|v| v.as_i64()).unwrap_or(0),
                        m.get("choresNum").and_then(|v| v.as_i64()).unwrap_or(0),
                        m.get("todoCheckNum").and_then(|v| v.as_i64()).unwrap_or(0),
                        m.get("todoNum").and_then(|v| v.as_i64()).unwrap_or(0),
                        m.get("starsNum").and_then(|v| v.as_i64()).unwrap_or(0));
                }
                let rr = chores.get("routineRecordsToday").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let done = rr.iter().filter(|r| r.get("status").and_then(|s| s.as_str()) == Some("done")).count();
                println!("  routines today: {} done / {} shown ({} registered)", done, rr.len(),
                    chores.get("routines").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0));
                println!("  todos: {} | reward history: {}",
                    chores.get("todos").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0),
                    chores.get("rewardHistory").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0));
            }
            Ok(())
        }
        "-h" | "--help" | "help" => {
            eprintln!("cozyla-bridge: Cozyla display read-only bridge (session from {}/session.env)", BRIDGE_DIR);
            usage();
        }
        other => {
            eprintln!("unknown subcommand: {:?}", other);
            usage();
        }
    }
}

fn run_full(
    client: &reqwest::blocking::Client,
    base: &str,
    token: &str,
    device_uid: &str,
    args: &[String],
) -> Result<()> {
    let _ = args;
    let bridge_dir = PathBuf::from(BRIDGE_DIR);
    let out_path = bridge_dir.join("bridge_out.json");
    let now = Utc::now();
    let utc_now_start = Utc.with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0).unwrap();
    let result = query_events(client, base, token, device_uid, utc_now_start - chrono::Duration::days(1), utc_now_start + chrono::Duration::days(14))?;
    let j = json!({ "result": result.clone() });

    let tab_list = tabs_list(client, base, token, device_uid)?;
    let mut groceries: HashMap<String, Value> = HashMap::new();
    for t in &tab_list {
        let tid = t.get("groceryTabId").and_then(|v| v.as_i64()).unwrap_or(0);
        let name = t.get("tabName").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let list = tab_groceries(client, base, token, device_uid, tid)?;
        groceries.insert(name, list);
    }
    let members = if bridge_dir.join("members.json").exists() {
        let mv: Value = serde_json::from_str(&fs::read_to_string(bridge_dir.join("members.json"))?)?;
        mv.get("result").cloned().unwrap_or(json!([]))
    } else { json!([]) };
    let chores = pull_chores(client, base, token, device_uid)?;
    let out = json!({ "pulled_at": now.to_rfc3339(), "events": result, "grocery_tabs": tab_list, "groceries": groceries, "members": members, "chores": chores, "week_pull": j });
    fs::write(&out_path, serde_json::to_string_pretty(&out)?)?;
    println!("Saved to {}", out_path.display());
    Ok(())
}
