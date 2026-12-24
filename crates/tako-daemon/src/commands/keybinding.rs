//! Keybindings: rebind, turn off, reset and switch presets. A built-in row keeps its keys; to
//! rebind one, it is turned off and your own row takes its command, so Reset can bring it back.
//! Activity records them under `setting`, which also tells the app to reload its keys.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Map, Value, json};
use tako_core::status::EntityType;
use tako_db::repo::{Record, keybinding::Keybinding};
use tako_db::seed::{self, Builtin};
use tako_proto::setup::{DisableParams, IdParams, PresetParams, RebindParams};

use super::{change, done, insert, read_back, update as update_row};
use crate::command::Change;

pub(super) fn rebind(c: &Connection, p: &RebindParams) -> Result<(Value, Vec<Change>)> {
    let keys = normal(&p.keys)?;
    let row = get(c, &p.id)?;
    let ctx = row.data.context.to_string();
    let mut changes = Vec::new();
    for id in clash(c, &ctx, &keys, &row)? {
        if !p.take_over {
            let other = get(c, &id)?.data;
            bail!("{keys} already runs {} in {ctx}", other.command);
        }
        changes.push(entry(&turn_off(c, &id)?, "keybinding.updated"));
    }
    // A row of yours already on these keys is off, or was just turned off: these replace it.
    c.execute(
        "DELETE FROM keybinding WHERE context = ?1 AND keys = ?2 AND is_builtin = 0 AND id <> ?3",
        params![ctx, keys, p.id],
    )?;
    // The action's own built-in on these keys: turning it back on is the change.
    let own: Option<String> = c
        .query_row(
            "SELECT id FROM keybinding WHERE context = ?1 AND keys = ?2 AND is_builtin = 1
             AND command = ?3 AND args_json IS ?4 AND id <> ?5",
            params![ctx, keys, row.data.command, row.data.args_json, p.id],
            |r| r.get(0),
        )
        .optional()?;
    let r = if let Some(own) = own {
        if !p.add {
            if row.data.is_builtin {
                turn_off(c, &p.id)?;
            } else {
                c.execute("DELETE FROM keybinding WHERE id = ?1", [&p.id])?;
            }
        }
        let mut on = Map::new();
        on.insert("disabled".into(), json!(false));
        update_row::<Keybinding>(c, &own, &on, &["disabled"])?
    } else if row.data.is_builtin || p.add {
        if !p.add {
            turn_off(c, &p.id)?;
        }
        let mut fields = Map::new();
        fields.insert("context".into(), json!(ctx));
        fields.insert("keys".into(), json!(keys));
        fields.insert("command".into(), json!(row.data.command));
        fields.insert("args_json".into(), json!(row.data.args_json));
        insert::<Keybinding>(c, &fields, &["context", "keys", "command", "args_json"])?
    } else {
        let mut fields = Map::new();
        fields.insert("keys".into(), json!(keys));
        update_row::<Keybinding>(c, &p.id, &fields, &["keys"])?
    };
    let (value, mut done) = done(&r, entry(&r, "keybinding.rebound"))?;
    changes.append(&mut done);
    Ok((value, changes))
}

fn turn_off(c: &Connection, id: &str) -> Result<Record<Keybinding>> {
    let mut off = Map::new();
    off.insert("disabled".into(), json!(true));
    update_row::<Keybinding>(c, id, &off, &["disabled"])
}

pub(super) fn disable(c: &Connection, p: &DisableParams) -> Result<(Value, Vec<Change>)> {
    let row = get(c, &p.id)?;
    if !p.disabled {
        let ctx = row.data.context.to_string();
        if let Some(id) = clash(c, &ctx, &row.data.keys, &row)?.first() {
            let other = get(c, id)?.data;
            bail!("{} already runs {} in {ctx}", row.data.keys, other.command);
        }
    }
    let mut fields = Map::new();
    fields.insert("disabled".into(), json!(p.disabled));
    let r = update_row::<Keybinding>(c, &p.id, &fields, &["disabled"])?;
    done(&r, entry(&r, "keybinding.updated"))
}

pub(super) fn reset(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let row = get(c, &p.id)?;
    if row.data.is_builtin {
        seed::reset(c, Builtin::Keybinding(row.data.context, &row.data.keys))?;
        let r = read_back::<Keybinding>(c, row.id)?;
        return done(&r, entry(&r, "keybinding.reset"));
    }
    c.execute("DELETE FROM keybinding WHERE id = ?1", [&p.id])?;
    // The built-ins it replaced: the same command, turned off.
    let builtin: Option<String> = c
        .query_row(
            "UPDATE keybinding SET disabled = 0 WHERE is_builtin = 1 AND disabled = 1
             AND context = ?1 AND command = ?2 AND args_json IS ?3 RETURNING id",
            params![
                row.data.context.to_string(),
                row.data.command,
                row.data.args_json
            ],
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = builtin else {
        // Your own row with no built-in behind it: removing it is the reset.
        return Ok((json!(null), vec![entry(&row, "keybinding.removed")]));
    };
    let r = get(c, &id)?;
    done(&r, entry(&r, "keybinding.reset"))
}

pub(super) fn preset(c: &Connection, p: &PresetParams) -> Result<(Value, Vec<Change>)> {
    seed::apply_keybinding_preset(c, &p.preset)?;
    let data = json!({"preset": p.preset});
    Ok((
        data.clone(),
        vec![Change {
            project_id: None,
            entity_type: EntityType::Setting,
            entity_id: "keys.preset".into(),
            action: "keybinding.preset",
            data: Some(data),
        }],
    ))
}

/// Keys with single spaces between strokes, lower-cased modifiers kept as typed.
fn normal(keys: &str) -> Result<String> {
    let out = keys.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        bail!("keys can't be empty");
    }
    Ok(out)
}

/// The rows `keys` clash with: those in `ctx` whose keys are the same, or a sequence these start
/// or extend, and that run another command (rows that are off, `row` itself, and the built-in
/// it replaces don't count).
fn clash(c: &Connection, ctx: &str, keys: &str, row: &Record<Keybinding>) -> Result<Vec<String>> {
    let mut stmt = c.prepare(
        "SELECT id, keys, command, args_json FROM keybinding
         WHERE context = ?1 AND disabled = 0 AND id <> ?2",
    )?;
    let others = stmt
        .query_map(params![ctx, row.id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mine: Vec<&str> = keys.split_whitespace().collect();
    let mut out = Vec::new();
    for (id, other_keys, command, args) in others {
        let same = command == row.data.command && args == row.data.args_json;
        let theirs: Vec<&str> = other_keys.split_whitespace().collect();
        let n = mine.len().min(theirs.len());
        if mine[..n] == theirs[..n] && !same {
            out.push(id);
        }
    }
    Ok(out)
}

fn get(c: &Connection, id: &str) -> Result<Record<Keybinding>> {
    read_back::<Keybinding>(c, id.parse().map_err(|e| anyhow!("bad id {id:?}: {e}"))?)
}

fn entry(r: &Record<Keybinding>, action: &'static str) -> Change {
    change(None, EntityType::Setting, action, r)
}
