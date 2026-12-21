//! Moved verbatim from `session_store.rs` (pure-move split for the
//! 1500-line limit). No behaviour change.

use std::collections::HashMap;

use anyhow::{Context, Result};
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use uuid::Uuid;

use super::layout::save_session_snapshot;
use crate::schema::{agent_blocks, blocks, pane_nodes, tabs, terminal_panes};
use crate::types::{
    PersistedAgentBlock, SerializedPaneLayout, SerializedSession, SerializedSplitDirection,
    SerializedTab, WindowChrome,
};

pub fn save_block(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    block: &crate::types::PersistedBlock,
    sort_order: i32,
) -> Result<()> {
    let output_json = serde_json::to_string(&block.lines).context("serialize block output")?;
    let status = match block.status {
        crate::types::PersistedRunStatus::Running => "running",
        crate::types::PersistedRunStatus::Success => "success",
        crate::types::PersistedRunStatus::Error => "error",
    };

    diesel::insert_into(blocks::table)
        .values((
            blocks::pane_uuid.eq(pane_uuid.as_bytes().to_vec()),
            blocks::command.eq(&block.command),
            blocks::cwd.eq(block.cwd.to_string_lossy().to_string()),
            blocks::output_json.eq(output_json),
            blocks::status.eq(status),
            blocks::exit_code.eq(block.exit_code),
            blocks::started_at_unix_ms.eq(block.started_at_unix_ms),
            blocks::duration_ms.eq(block.duration_ms.map(|v| v as i64)),
            blocks::expanded.eq(block.expanded as i32),
            blocks::bookmarked.eq(block.bookmarked as i32),
            blocks::sort_order.eq(sort_order),
            blocks::created_at_unix_ms.eq(block.created_at_unix_ms),
        ))
        .execute(conn)?;
    Ok(())
}

pub fn delete_blocks_for_pane(conn: &mut SqliteConnection, pane_uuid: Uuid) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    diesel::delete(blocks::table.filter(blocks::pane_uuid.eq(uuid_bytes))).execute(conn)?;
    Ok(())
}

pub fn trim_blocks_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    max_blocks: i64,
) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let ids: Vec<i32> = blocks::table
        .filter(blocks::pane_uuid.eq(&uuid_bytes))
        .order(blocks::sort_order.desc())
        .select(blocks::id)
        .load(conn)?;

    if ids.len() as i64 <= max_blocks {
        return Ok(());
    }

    let to_delete: Vec<i32> = ids.into_iter().skip(max_blocks as usize).collect();
    diesel::delete(blocks::table.filter(blocks::id.eq_any(to_delete))).execute(conn)?;
    Ok(())
}

pub fn import_legacy_json(conn: &mut SqliteConnection, json: &str) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct LegacyTab {
        id: usize,
        title: String,
        custom_label: Option<String>,
        color: Option<String>,
        root_layout: LegacyLayout,
    }

    #[derive(serde::Deserialize)]
    enum LegacyLayout {
        Single {
            cwd: std::path::PathBuf,
        },
        Split {
            direction: SerializedSplitDirection,
            left_or_top: Box<LegacyLayout>,
            right_or_bottom: Box<LegacyLayout>,
            size: f32,
        },
    }

    #[derive(serde::Deserialize)]
    struct LegacySession {
        tabs: Vec<LegacyTab>,
        active_tab_id: usize,
    }

    let legacy: LegacySession = serde_json::from_str(json).context("parse legacy session.json")?;

    fn convert(layout: LegacyLayout) -> SerializedPaneLayout {
        match layout {
            LegacyLayout::Single { cwd } => SerializedPaneLayout::Single {
                uuid: Uuid::new_v4(),
                cwd,
                shell_title: None,
                is_active: false,
                clear_gap_height_px: 0.0,
                clear_gap_before_block_id: None,
                clear_gap_after_all: false,
                agent_id: None,
                browser_url: None,
            },
            LegacyLayout::Split {
                direction,
                left_or_top,
                right_or_bottom,
                size,
            } => SerializedPaneLayout::Split {
                direction,
                left_or_top: Box::new(convert(*left_or_top)),
                right_or_bottom: Box::new(convert(*right_or_bottom)),
                size,
            },
        }
    }

    let session = SerializedSession {
        tabs: legacy
            .tabs
            .into_iter()
            .map(|t| SerializedTab {
                id: t.id,
                title: t.title,
                custom_label: t.custom_label,
                color: t.color,
                root_layout: convert(t.root_layout),
                hidden_from_sidebar: false,
                owner_pane_uuid: None,
            })
            .collect(),
        active_tab_id: legacy.active_tab_id,
        active_pane_uuid: None,
        chrome: WindowChrome::default(),
        document: Default::default(),
        layouts: Default::default(),
    };

    save_session_snapshot(conn, &session)
}

pub(super) fn bytes_to_uuid(bytes: &[u8]) -> Result<Uuid> {
    let arr: [u8; 16] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid uuid bytes length {}", bytes.len()))?;
    Ok(Uuid::from_bytes(arr))
}

// ── Agent block persistence ───────────────────────────────────────────────────

pub fn save_agent_block(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    block: &PersistedAgentBlock,
    sort_order: i32,
) -> Result<()> {
    use diesel::prelude::*;
    let uuid_bytes = pane_uuid.as_bytes().to_vec();

    let existing_id: Option<i32> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .filter(agent_blocks::sort_order.eq(sort_order))
        .select(agent_blocks::id)
        .first::<i32>(conn)
        .optional()?;

    if let Some(id_val) = existing_id {
        diesel::update(agent_blocks::table.filter(agent_blocks::id.eq(id_val)))
            .set((
                agent_blocks::conversation_id.eq(block.conversation_id.as_bytes().to_vec()),
                agent_blocks::kind_json.eq(&block.kind_json),
            ))
            .execute(conn)?;
    } else {
        diesel::insert_into(agent_blocks::table)
            .values((
                agent_blocks::pane_uuid.eq(uuid_bytes),
                agent_blocks::conversation_id.eq(block.conversation_id.as_bytes().to_vec()),
                agent_blocks::kind_json.eq(&block.kind_json),
                agent_blocks::sort_order.eq(sort_order),
                agent_blocks::created_at_unix_ms.eq(block.created_at_unix_ms),
            ))
            .execute(conn)?;
    }
    Ok(())
}

pub fn delete_agent_blocks_for_pane(conn: &mut SqliteConnection, pane_uuid: Uuid) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    diesel::delete(agent_blocks::table.filter(agent_blocks::pane_uuid.eq(uuid_bytes)))
        .execute(conn)?;
    Ok(())
}

/// Trim agent blocks to the most recent `max_blocks` for `pane_uuid`.
pub fn trim_agent_blocks_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    max_blocks: i64,
) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let ids: Vec<i32> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .order(agent_blocks::sort_order.desc())
        .select(agent_blocks::id)
        .load(conn)?;

    if ids.len() as i64 <= max_blocks {
        return Ok(());
    }

    let to_delete: Vec<i32> = ids.into_iter().skip(max_blocks as usize).collect();
    diesel::delete(agent_blocks::table.filter(agent_blocks::id.eq_any(to_delete))).execute(conn)?;
    Ok(())
}

/// The highest `sort_order` used by any agent block for `pane_uuid`, across
/// every conversation (including ones not currently loaded into memory).
/// Callers that renumber a freshly-loaded block set must bump their next-id
/// counter above this, or a future save can silently collide with (and
/// overwrite) an unloaded older conversation's row — see the session-history
/// design notes for why this matters.
pub fn max_sort_order_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
) -> Result<Option<i32>> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let max: Option<i32> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .select(diesel::dsl::max(agent_blocks::sort_order))
        .first(conn)
        .context("max sort_order for pane")?;
    Ok(max)
}

/// All agent blocks for one specific past conversation in a pane, ordered
/// oldest-first — the counterpart to `load_session`'s "latest conversation
/// only" restore, used to resume a conversation picked from the session
/// history browser.
pub fn load_conversation(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    conversation_id: Uuid,
) -> Result<Vec<PersistedAgentBlock>> {
    let pane_bytes = pane_uuid.as_bytes().to_vec();
    let conv_bytes = conversation_id.as_bytes().to_vec();
    let rows: Vec<(String, i64)> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&pane_bytes))
        .filter(agent_blocks::conversation_id.eq(&conv_bytes))
        .order(agent_blocks::sort_order.asc())
        .select((agent_blocks::kind_json, agent_blocks::created_at_unix_ms))
        .load(conn)
        .context("load conversation")?;
    Ok(rows
        .into_iter()
        .map(|(kind_json, created_at_unix_ms)| PersistedAgentBlock {
            kind_json,
            conversation_id,
            created_at_unix_ms,
        })
        .collect())
}

/// Summaries of past conversations for a pane, most-recently-active first,
/// capped at `limit` — backs the session history browser's list.
/// Persist one command into the GLOBAL, never-cleared `command_history` table
/// (the ↑/↓ popover's source). Upserts: re-running a command bumps its timestamp
/// and use-count rather than adding a duplicate row.
pub fn save_command_history(
    conn: &mut SqliteConnection,
    command: &str,
    at_unix_ms: i64,
) -> Result<()> {
    use crate::schema::command_history::dsl;
    let command = command.trim();
    if command.is_empty() {
        return Ok(());
    }
    diesel::insert_into(dsl::command_history)
        .values((
            dsl::command.eq(command),
            dsl::last_used_at_unix_ms.eq(at_unix_ms),
            dsl::use_count.eq(1),
        ))
        .on_conflict(dsl::command)
        .do_update()
        .set((
            dsl::last_used_at_unix_ms.eq(at_unix_ms),
            dsl::use_count.eq(dsl::use_count + 1),
        ))
        .execute(conn)
        .context("save command history")?;
    Ok(())
}

/// Recent shell commands for the ↑/↓ history popover, most recent first. Reads
/// the dedicated `command_history` table (global, never wiped on close — unlike
/// `blocks`). Rows are already unique per command.
pub fn recent_commands(conn: &mut SqliteConnection, limit: usize) -> Result<Vec<(String, i64)>> {
    use crate::schema::command_history::dsl;
    dsl::command_history
        .select((dsl::command, dsl::last_used_at_unix_ms))
        .order(dsl::last_used_at_unix_ms.desc())
        .limit(limit as i64)
        .load(conn)
        .context("load recent commands")
}

pub fn conversation_summaries_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    limit: i64,
) -> Result<Vec<crate::types::ConversationSummary>> {
    use crate::types::ConversationSummary;

    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let rows: Vec<(Vec<u8>, String, i64)> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .order(agent_blocks::sort_order.asc())
        .select((
            agent_blocks::conversation_id,
            agent_blocks::kind_json,
            agent_blocks::created_at_unix_ms,
        ))
        .load(conn)
        .context("load agent blocks for conversation summaries")?;

    // Group in memory — rows are already sort_order-ascending, so the first
    // occurrence of a conversation_id is its earliest block (title source)
    // and the last occurrence's timestamp is its most recent activity.
    let mut by_conv: HashMap<Uuid, ConversationSummary> = HashMap::new();
    let mut order: Vec<Uuid> = Vec::new();
    for (conv_bytes, kind_json, created_at) in rows {
        let conv_id = bytes_to_uuid(&conv_bytes)?;
        match by_conv.get_mut(&conv_id) {
            Some(summary) => {
                summary.last_activity_unix_ms = created_at;
                summary.block_count += 1;
            }
            None => {
                order.push(conv_id);
                by_conv.insert(
                    conv_id,
                    ConversationSummary {
                        conversation_id: conv_id,
                        started_at_unix_ms: created_at,
                        last_activity_unix_ms: created_at,
                        block_count: 1,
                        first_block_kind_json: Some(kind_json),
                    },
                );
            }
        }
    }

    let mut summaries: Vec<ConversationSummary> = order
        .into_iter()
        .filter_map(|id| by_conv.remove(&id))
        .collect();
    summaries.sort_by(|a, b| b.last_activity_unix_ms.cmp(&a.last_activity_unix_ms));
    summaries.truncate(limit.max(0) as usize);
    Ok(summaries)
}

/// Cap the number of DISTINCT conversations retained per pane at
/// `max_conversations`, deleting every row of the oldest excess conversations
/// (by last activity) in one shot. Never trims mid-conversation — a browsable
/// past conversation is never left truncated.
pub fn trim_agent_conversations_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    max_conversations: i64,
) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let rows: Vec<Vec<u8>> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .order(agent_blocks::sort_order.asc())
        .select(agent_blocks::conversation_id)
        .load(conn)
        .context("load conversation ids for trim")?;

    // Last-occurrence index per conversation_id gives last-activity order
    // without needing a GROUP BY.
    let mut last_index: HashMap<Vec<u8>, usize> = HashMap::new();
    for (idx, conv_bytes) in rows.iter().enumerate() {
        last_index.insert(conv_bytes.clone(), idx);
    }
    if last_index.len() as i64 <= max_conversations {
        return Ok(());
    }
    let mut uniq: Vec<Vec<u8>> = last_index.keys().cloned().collect();
    uniq.sort_by_key(|k| last_index[k]);

    let excess = uniq.len() - max_conversations.max(0) as usize;
    let to_delete: Vec<Vec<u8>> = uniq.into_iter().take(excess).collect();
    if to_delete.is_empty() {
        return Ok(());
    }
    diesel::delete(
        agent_blocks::table
            .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
            .filter(agent_blocks::conversation_id.eq_any(to_delete)),
    )
    .execute(conn)?;
    Ok(())
}

/// Wipe all session state from SQLite (tabs, panes, blocks, agent blocks).
/// Called synchronously on app close so the next launch starts with a clean slate.
/// JSONL transcripts on disk are left untouched — they serve as context for
/// future sessions and are never deleted here.
pub fn clear_all_session_data(conn: &mut SqliteConnection) -> Result<()> {
    conn.transaction(|conn| {
        diesel::delete(agent_blocks::table).execute(conn)?;
        diesel::delete(blocks::table).execute(conn)?;
        diesel::delete(terminal_panes::table).execute(conn)?;
        diesel::delete(pane_nodes::table).execute(conn)?;
        diesel::delete(tabs::table).execute(conn)?;
        Ok(())
    })
}

pub fn update_clear_gap(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
    height_px: f32,
    before_block_id: Option<i32>,
    after_all: bool,
) -> Result<()> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    diesel::update(terminal_panes::table.filter(terminal_panes::uuid.eq(uuid_bytes)))
        .set((
            terminal_panes::clear_gap_height_px.eq(height_px),
            terminal_panes::clear_gap_before_block_id.eq(before_block_id),
            terminal_panes::clear_gap_after_all.eq(after_all as i32),
        ))
        .execute(conn)?;
    Ok(())
}

/// Load one pane's terminal blocks in `sort_order.asc` order, using the same
/// row mapping as the bulk loader in `load_session`.
pub fn load_blocks_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
) -> Result<Vec<crate::types::PersistedBlock>> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let rows: Vec<(
        String,
        String,
        String,
        String,
        Option<i32>,
        Option<i64>,
        Option<i64>,
        i32,
        i32,
        i32,
        i64,
    )> = blocks::table
        .filter(blocks::pane_uuid.eq(&uuid_bytes))
        .order(blocks::sort_order.asc())
        .select((
            blocks::command,
            blocks::cwd,
            blocks::output_json,
            blocks::status,
            blocks::exit_code,
            blocks::started_at_unix_ms,
            blocks::duration_ms,
            blocks::expanded,
            blocks::bookmarked,
            blocks::sort_order,
            blocks::created_at_unix_ms,
        ))
        .load(conn)
        .context("load blocks for pane")?;
    Ok(rows
        .into_iter()
        .map(
            |(
                command,
                cwd,
                output_json,
                status,
                exit_code,
                started_at_unix_ms,
                duration_ms,
                expanded,
                bookmarked,
                _sort,
                created_at_unix_ms,
            )| {
                let lines = serde_json::from_str(&output_json).unwrap_or_default();
                crate::types::PersistedBlock {
                    command,
                    cwd: cwd.into(),
                    lines,
                    status: match status.as_str() {
                        "running" => crate::types::PersistedRunStatus::Running,
                        "error" => crate::types::PersistedRunStatus::Error,
                        _ => crate::types::PersistedRunStatus::Success,
                    },
                    exit_code,
                    started_at_unix_ms,
                    duration_ms: duration_ms.map(|v| v as u64),
                    expanded: expanded != 0,
                    bookmarked: bookmarked != 0,
                    created_at_unix_ms,
                }
            },
        )
        .collect())
}

/// Load one pane's agent blocks in `sort_order.asc` order, using the same
/// mapping as the bulk loader (latest conversation only).
pub fn load_agent_blocks_for_pane(
    conn: &mut SqliteConnection,
    pane_uuid: Uuid,
) -> Result<Vec<crate::types::PersistedAgentBlock>> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let rows: Vec<(Vec<u8>, String, i32, i64)> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .order(agent_blocks::sort_order.asc())
        .select((
            agent_blocks::conversation_id,
            agent_blocks::kind_json,
            agent_blocks::sort_order,
            agent_blocks::created_at_unix_ms,
        ))
        .load(conn)
        .context("load agent blocks for pane")?;
    let mut out: Vec<crate::types::PersistedAgentBlock> = rows
        .into_iter()
        .map(|(conv_bytes, kind_json, _sort, created_at_unix_ms)| {
            let conversation_id = bytes_to_uuid(&conv_bytes).unwrap_or_else(|_| Uuid::nil());
            crate::types::PersistedAgentBlock {
                kind_json,
                conversation_id,
                created_at_unix_ms,
            }
        })
        .collect();
    if let Some(latest) = out.last().map(|b| b.conversation_id) {
        out.retain(|b| b.conversation_id == latest);
    }
    Ok(out)
}

/// Whether `pane` has any block rows (terminal or agent) in `conn`.
pub fn pane_has_rows(conn: &mut SqliteConnection, pane_uuid: Uuid) -> Result<bool> {
    let uuid_bytes = pane_uuid.as_bytes().to_vec();
    let blocks_count: i64 = blocks::table
        .filter(blocks::pane_uuid.eq(&uuid_bytes))
        .count()
        .get_result(conn)
        .unwrap_or(0);
    if blocks_count > 0 {
        return Ok(true);
    }
    let agent_count: i64 = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&uuid_bytes))
        .count()
        .get_result(conn)
        .unwrap_or(0);
    Ok(agent_count > 0)
}

/// Transactionally copy one pane's terminal + agent blocks from `source` to
/// `target`, re-sequencing `sort_order` values sequentially from 0.
/// Returns the total number of rows copied.
pub fn copy_pane_blocks(
    source: &mut SqliteConnection,
    target: &mut SqliteConnection,
    pane_uuid: Uuid,
) -> Result<usize> {
    let pane_bytes = pane_uuid.as_bytes().to_vec();
    let block_rows: Vec<(
        String,
        String,
        String,
        String,
        Option<i32>,
        Option<i64>,
        Option<i64>,
        i32,
        i32,
        i64,
    )> = blocks::table
        .filter(blocks::pane_uuid.eq(&pane_bytes))
        .order(blocks::sort_order.asc())
        .select((
            blocks::command,
            blocks::cwd,
            blocks::output_json,
            blocks::status,
            blocks::exit_code,
            blocks::started_at_unix_ms,
            blocks::duration_ms,
            blocks::expanded,
            blocks::bookmarked,
            blocks::created_at_unix_ms,
        ))
        .load(source)
        .context("load source blocks for copy")?;
    let agent_rows: Vec<(Vec<u8>, String, i64)> = agent_blocks::table
        .filter(agent_blocks::pane_uuid.eq(&pane_bytes))
        .order(agent_blocks::sort_order.asc())
        .select((
            agent_blocks::conversation_id,
            agent_blocks::kind_json,
            agent_blocks::created_at_unix_ms,
        ))
        .load(source)
        .context("load source agent blocks for copy")?;

    target.transaction(|target| {
        for (idx, row) in block_rows.iter().enumerate() {
            diesel::insert_into(blocks::table)
                .values((
                    blocks::pane_uuid.eq(pane_bytes.clone()),
                    blocks::command.eq(&row.0),
                    blocks::cwd.eq(&row.1),
                    blocks::output_json.eq(&row.2),
                    blocks::status.eq(&row.3),
                    blocks::exit_code.eq(row.4),
                    blocks::started_at_unix_ms.eq(row.5),
                    blocks::duration_ms.eq(row.6),
                    blocks::expanded.eq(row.7),
                    blocks::bookmarked.eq(row.8),
                    blocks::sort_order.eq(idx as i32),
                    blocks::created_at_unix_ms.eq(row.9),
                ))
                .execute(target)?;
        }
        for (idx, (conv_id, kind_json, created_at)) in agent_rows.iter().enumerate() {
            diesel::insert_into(agent_blocks::table)
                .values((
                    agent_blocks::pane_uuid.eq(pane_bytes.clone()),
                    agent_blocks::conversation_id.eq(conv_id.clone()),
                    agent_blocks::kind_json.eq(kind_json),
                    agent_blocks::sort_order.eq(idx as i32),
                    agent_blocks::created_at_unix_ms.eq(*created_at),
                ))
                .execute(target)?;
        }
        Ok(block_rows.len() + agent_rows.len())
    })
}
