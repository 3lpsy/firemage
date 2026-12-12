use super::{
    invocation::Invocation,
    recovery::{is_set, link, save},
};
use anyhow::{Context, bail, ensure};
use ipnet::IpNet;
use serde_json::{Value, json};
use std::{net::IpAddr, process::ExitCode};

/// Applies one `ip` call to `state`. `Some` is a simulated failure, which skips the final save.
pub fn apply(state: &mut Value, call: &Invocation) -> anyhow::Result<Option<ExitCode>> {
    let args = call.words();
    let family = match args.first() {
        Some(&"-4") => Some(0),
        Some(&"-6") => Some(1),
        _ => None,
    };
    let index = family.context("missing address family");
    if args.contains(&"show") {
        println!("{}", show(state, &args, family)?);
        return Ok(None);
    }
    if args.contains(&"get") {
        let destination = after(&args, "get")?;
        let routes = state["routes"][index?].as_array().context("routes")?;
        let matching: Vec<&Value> = routes
            .iter()
            .filter(|route| {
                route["dst"].as_str().and_then(|dst| dst.split('/').next()) == Some(destination)
                    && route["table"] != 254
            })
            .collect();
        println!("{}", json!(matching));
        return Ok(None);
    }
    match args.as_slice() {
        ["link", "set", .., last] if args.contains(&"alias") => {
            if is_set(&state["fail_alias_with_foreign"]) {
                let foreign = take(state, "fail_alias_with_foreign")?;
                list(state, "routes", 0)?.push(foreign);
                save(&call.root, state)?;
                eprintln!("alias mutation failed");
                return Ok(Some(ExitCode::FAILURE));
            }
            link(state)?.insert("ifalias".into(), json!(last));
        }
        ["link", "set", .., last @ ("up" | "down")] => {
            let is_up = *last == "up";
            link(state)?.insert(
                "flags".into(),
                json!(if is_up { vec!["UP"] } else { vec![] }),
            );
            if !is_up {
                let device = link(state)?.get("ifname").cloned().context("link name")?;
                for family in 0..2 {
                    list(state, "routes", family)?.retain(|route| !is_referencing(route, &device));
                }
            }
        }
        ["link", "delete", ..] => {
            let device = link(state)?.get("ifname").cloned().context("link name")?;
            neighbors(state)?.retain(|row| row["dev"] != device);
            state["link"] = Value::Null;
        }
        [_, "address", "replace", ..] => {}
        [_, "neigh", "replace", ..] => return neighbor(state, &args, family),
        [_, "rule", "add", ..] => {
            let rule = json!({"priority": int(&args, "priority")?, "src": "all",
                "table": int(&args, "lookup")?, "protocol": int(&args, "protocol")?});
            list(state, "rules", index?)?.push(rule);
        }
        [_, "rule", "del", ..] => {
            let table = int(&args, "lookup")?;
            list(state, "rules", index?)?.retain(|rule| rule["table"] != table);
        }
        [_, "route", "add" | "replace" | "del", ..] => route(state, &args, index?)?,
        _ => bail!("unexpected ip call {args:?}"),
    }
    Ok(None)
}

fn show(state: &Value, args: &[&str], family: Option<usize>) -> anyhow::Result<Value> {
    let index = family.context("missing address family");
    Ok(if args.contains(&"link") {
        if is_set(&state["link"]) {
            json!([state["link"]])
        } else {
            json!([])
        }
    } else if args.contains(&"address") {
        state["addresses"].clone()
    } else if args.contains(&"route") {
        state["routes"][index?].clone()
    } else if args.contains(&"neigh") {
        let device = after(args, "dev")?;
        let rows = state["neighbors"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let family = json!(family);
        json!(
            rows.iter()
                .filter(|row| row["family"] == family && row["dev"] == device)
                .collect::<Vec<_>>()
        )
    } else {
        state["rules"][index?].clone()
    })
}

/// `-4|-6 neigh replace DST lladdr MAC nud permanent dev DEVICE`, optionally changing the link
/// afterwards as a concurrent operator would.
fn neighbor(
    state: &mut Value,
    args: &[&str],
    family: Option<usize>,
) -> anyhow::Result<Option<ExitCode>> {
    ensure!(
        args.len() == 10 && args[4] == "lladdr" && args[6..9] == ["nud", "permanent", "dev"],
        "unexpected neighbour call {args:?}"
    );
    if is_set(&state["fail_neighbor"]) {
        eprintln!("neighbor mutation failed");
        return Ok(Some(ExitCode::FAILURE));
    }
    let (device, destination) = (args[9], args[3]);
    let address: IpAddr = destination.parse()?;
    ensure!(address.is_ipv6() == (family == Some(1)), "{args:?}");
    let family = json!(family);
    let rows = neighbors(state)?;
    rows.retain(|row| {
        !(row["family"] == family && row["dev"] == device && row["dst"] == destination)
    });
    rows.push(json!({"family": family, "dev": device, "dst": destination,
        "lladdr": args[5], "state": ["PERMANENT"]}));
    if is_set(&state["change_after_neighbor"]) {
        let Value::Object(change) = take(state, "change_after_neighbor")? else {
            bail!("change_after_neighbor must be an object");
        };
        link(state)?.extend(change);
    }
    Ok(None)
}

/// Replaces any route to the same network in the same table, as the kernel keys them.
fn route(state: &mut Value, args: &[&str], family: usize) -> anyhow::Result<()> {
    let is_unreachable = args.contains(&"unreachable");
    let destination = *args
        .get(if is_unreachable { 4 } else { 3 })
        .context("route destination")?;
    let table = int(args, "table")?;
    let target = network(destination)?;
    let routes = list(state, "routes", family)?;
    let mut retained = Vec::new();
    for route in std::mem::take(routes) {
        let is_replaced = route["table"] == table
            && network(route["dst"].as_str().context("route destination")?)? == target;
        if !is_replaced {
            retained.push(route);
        }
    }
    *routes = retained;
    if args[2] == "del" {
        return Ok(());
    }
    let mut route = json!({"dst": destination, "table": table, "protocol": int(args, "proto")?,
        "metric": int(args, "metric")?, "scope": after(args, "scope")?, "flags": []});
    if is_unreachable {
        route["type"] = json!("unreachable");
    } else {
        route["dev"] = json!(after(args, "dev")?);
        route["prefsrc"] = json!(after(args, "src")?);
    }
    routes.push(route);
    Ok(())
}

fn is_referencing(route: &Value, device: &Value) -> bool {
    route.get("dev") == Some(device)
        || ["nexthops", "multipath"].iter().any(|key| {
            route[key]
                .as_array()
                .is_some_and(|hops| hops.iter().any(|hop| is_referencing(hop, device)))
        })
}

/// The network an address or prefix names, host bits cleared.
fn network(text: &str) -> anyhow::Result<IpNet> {
    let network = match text.parse::<IpNet>() {
        Ok(network) => network,
        Err(_) => IpNet::from(text.parse::<IpAddr>()?),
    };
    Ok(network.trunc())
}

fn after<'a>(args: &[&'a str], word: &str) -> anyhow::Result<&'a str> {
    let index = args.iter().position(|arg| *arg == word);
    index
        .and_then(|index| args.get(index + 1).copied())
        .with_context(|| format!("missing {word} value in {args:?}"))
}

fn int(args: &[&str], word: &str) -> anyhow::Result<i64> {
    Ok(after(args, word)?.parse()?)
}

fn list<'a>(state: &'a mut Value, key: &str, family: usize) -> anyhow::Result<&'a mut Vec<Value>> {
    state[key]
        .get_mut(family)
        .and_then(Value::as_array_mut)
        .with_context(|| format!("no {key} for family {family}"))
}

fn neighbors(state: &mut Value) -> anyhow::Result<&mut Vec<Value>> {
    let state = state.as_object_mut().context("state")?;
    state
        .entry("neighbors")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .context("neighbors")
}

/// Removes a one-shot switch from the state.
fn take(state: &mut Value, key: &str) -> anyhow::Result<Value> {
    let state = state.as_object_mut().context("state")?;
    state.remove(key).with_context(|| format!("no {key}"))
}
