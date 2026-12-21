# Sends one agent conversation, then everything added to it, as frames on
# stdout. `provider`, `id`, `cwd`, `base`, `first` and `most` are set above
# this text; `last` and `sent` say what an earlier stream already brought.
# Ends as soon as the desktop hangs up (stdin closes).
PATH="$HOME/.opencode/bin:$HOME/.local/bin:$HOME/.bun/bin:$PATH:/usr/local/bin:/opt/homebrew/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
if [ -z "$base" ]; then
  case "$provider" in
    claude) base="${CLAUDE_CONFIG_DIR:-$HOME/.claude}" ;;
    codex) base="${CODEX_HOME:-$HOME/.codex}" ;;
    copilot) base="${COPILOT_HOME:-$HOME/.copilot}" ;;
    cursor-agent) base="$HOME/.cursor" ;;
    gemini) base="$HOME/.gemini" ;;
    qwen) base="$HOME/.qwen" ;;
    opencode) base="$data/opencode" ;;
    mimo) base="$data/mimocode" ;;
  esac
fi
first_file() { for one in "$@"; do [ -f "$one" ] && { printf '%s\n' "$one"; return; }; done; }
newest() { ls -td "$@" 2>/dev/null | head -n 1; }
# Between two looks; ends the worker if the script itself was killed.
pause() { kill -0 $$ 2>/dev/null || exit 0; sleep "$1" 2>/dev/null || sleep 1; }
# Size and time of a file, in GNU's and BSD's spelling.
stamp() { stat -c '%s %Y' "$1" 2>/dev/null || stat -f '%z %m' "$1" 2>/dev/null; }

by_id() {
  [ -n "$id" ] || return
  case "$provider" in
    claude) first_file "$base/projects/$folder/$id.jsonl" "$base"/projects/*/"$id.jsonl" ;;
    codex) newest "$base"/sessions/*/*/*/rollout-*-"$id.jsonl" ;;
    copilot) first_file "$base/session-state/$id/events.jsonl" ;;
    cursor-agent) first_file "$base"/projects/*/agent-transcripts/"$id/$id.jsonl" ;;
    gemini|qwen)
      short=$(printf '%.8s' "$id")
      for one in "$base"/tmp/*/chats/session-*"$short"*; do
        [ -f "$one" ] && head -c 262144 "$one" | grep -q "\"sessionId\": *\"$id\"" && { printf '%s\n' "$one"; return; }
      done ;;
  esac
}
in_folder() {
  case "$provider" in
    claude) newest "$base/projects/$folder"/*.jsonl ;;
    cursor-agent)
      chat=$(newest "$base/projects/$folder/agent-transcripts"/*/)
      [ -n "$chat" ] && newest "$chat"*.jsonl ;;
  esac
}

# Whole lines between two offsets, less what no chat shows (more than half
# of Claude's file) and less the line a late start cut in two.
piece() {
  tail -c "+$((from + 1))" "$file" | head -c "$((size - from))" |
    if [ "$cut" = 1 ]; then sed 1d; else cat; fi |
    if [ "$provider" = claude ]; then LC_ALL=C grep -E '"type": ?"(user|assistant)"'; else cat; fi
}
send_piece() {
  [ "$size" -gt "$from" ] || { [ "$reset" = 1 ] && printf 'F 1 0 %s %s\n' "$size" "$file"; return; }
  count=$(piece | wc -c | tr -d ' ')
  if [ "$reset" = 1 ] || [ "$count" -gt 0 ]; then
    printf 'F %s %s %s %s\n' "$reset" "$count" "$size" "$file"
    [ "$count" -gt 0 ] && piece
  fi
}
whole_file() { [ "$provider" = gemini ] || [ "$provider" = qwen ]; }

follow_file() {
  seen= fixed=
  while :; do
    if [ -z "$fixed" ] || [ ! -f "$fixed" ]; then fixed=$(by_id); fi
    file=${fixed:-$(in_folder)}
    now=
    [ -n "$file" ] && now=$(stamp "$file")
    if [ -z "$now" ]; then
      [ "$last" = none ] || printf 'N\n'
      last=none
      pause 1
      continue
    fi
    if [ "$now" = "$seen" ] && [ "$file" = "$last" ]; then pause 0.4; continue; fi
    size=${now%% *} reset=0 from=$sent cut=0
    if [ "$file" != "$last" ] || [ "$size" -lt "$sent" ]; then reset=1 from=0; fi
    if whole_file; then
      # Rewritten, not only added to.
      reset=1 from=0
    elif [ "$size" -gt 0 ] && [ "$(tail -c "+$size" "$file" | head -c 1 | wc -l)" -eq 0 ]; then
      # A line is being written.
      pause 0.2
      continue
    fi
    if [ "$reset" = 1 ] && ! whole_file; then
      # The end of a long conversation shows at once, the rest follows.
      if [ "$size" -gt "$first" ]; then from=$((size - first)) cut=1; send_piece; fi
      if [ "$size" -gt "$most" ]; then from=$((size - most)); else from=0 cut=0; fi
    fi
    send_piece
    last=$file sent=$size seen=$now
    pause 0.4
  done
}

# The OpenCode family without Python: its own command reads the database.
# Each call starts the whole program, so it is asked less often.
follow_command() {
  if [ "$provider" = mimo ]; then tool=mimo; else tool=opencode; fi
  command -v "$tool" >/dev/null 2>&1 || { printf 'E\n'; return; }
  quoted() { printf '%s' "$1" | sed "s/'/''/g"; }
  if [ -n "$id" ]; then which="'$(quoted "$id")'"; else
    which="(SELECT id FROM session WHERE directory = '$(quoted "$cwd")' AND parent_id IS NULL ORDER BY time_updated DESC LIMIT 1)"
  fi
  seen=
  while :; do
    now="$(stamp "$db") $(stamp "$db-wal")"
    if [ "$now" != "$seen" ]; then
      rows=$("$tool" db "SELECT m.session_id AS session, m.id AS message, m.time_created AS at, m.data AS data, p.id AS part, p.data AS body FROM message m LEFT JOIN part p ON p.message_id = m.id AND json_extract(p.data, '\$.type') IN ('text', 'tool') WHERE m.session_id = $which" --format json 2>/dev/null) || { printf 'E\n'; return; }
      printf 'J %s\n%s' "$(printf '%s' "$rows" | wc -c | tr -d ' ')" "$rows"
      seen=$now
    fi
    pause 2
  done
}

follow() {
  case "$provider" in
    opencode|mimo)
      if [ "$provider" = mimo ]; then db="$base/mimocode.db"; else db="$base/opencode.db"; fi
      if [ ! -f "$db" ]; then printf 'N\n'; while [ ! -f "$db" ]; do pause 1; done; fi
      if command -v python3 >/dev/null 2>&1 && python3 -c 'import sqlite3' 2>/dev/null; then
        exec python3 -u -c "$reader" "$db" "$id" "$cwd"
      fi
      follow_command ;;
    *) follow_file ;;
  esac
}

follow &
worker=$!
# Only the worker holds stdout now: its end is the stream's end.
exec >/dev/null
cat
kill "$worker" 2>/dev/null
