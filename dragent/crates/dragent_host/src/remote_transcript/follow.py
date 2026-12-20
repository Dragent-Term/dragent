# Sends one OpenCode-family conversation, then its changed messages and
# parts. Only what the chat shows is sent: tool results can be gigabytes.
import json, os, sqlite3, sys, time

db, wanted, cwd = sys.argv[1:4]
parent = os.getppid()


def stamp():
    out = []
    for path in (db, db + "-wal"):
        try:
            info = os.stat(path)
            out.append((info.st_size, info.st_mtime_ns))
        except OSError:
            out.append(None)
    return out


def slim(text):
    try:
        part = json.loads(text)
        state = part.get("state")
        if isinstance(state, dict):
            for key in ("output", "metadata", "attachments"):
                state.pop(key, None)
        part.pop("metadata", None)
        part.pop("summary", None)
        return json.dumps(part, ensure_ascii=False)
    except (ValueError, AttributeError):
        return text


def send(head, body=b""):
    sys.stdout.buffer.write(head.encode() + b"\n" + body)
    sys.stdout.buffer.flush()


def changed(link, table, columns, only, session, known, since):
    """Rows added or changed since the last look, and the newest time seen."""
    rows = []
    query = "SELECT id, time_updated, %s, data FROM %s WHERE session_id = ? AND time_updated >= ?%s" % (columns, table, only)
    for key, at, extra, data in link.execute(query, (session, since)):
        since = max(since, at)
        mark = hash((at, data))
        if known.get(key) != mark:
            known[key] = mark
            rows.append([key, extra, slim(data)])
    return rows, since


SHOWN = " AND json_extract(data, '$.type') IN ('text', 'tool')"
session, messages, parts, since_message, since_part = None, {}, {}, 0, 0
seen, told_none = None, False
while os.getppid() == parent:
    now = stamp()
    if now == seen:
        time.sleep(0.4)
        continue
    try:
        link = sqlite3.connect("file:%s?mode=ro" % db.replace("%", "%25").replace("?", "%3f").replace("#", "%23"), uri=True, timeout=2)
        try:
            link.execute("BEGIN")
            current = wanted or (link.execute(
                "SELECT id FROM session WHERE directory = ? AND parent_id IS NULL ORDER BY time_updated DESC LIMIT 1", (cwd,)
            ).fetchone() or [None])[0]
            if current is None:
                if not told_none:
                    send("N")
                told_none, session = True, None
            else:
                def count(table, only):
                    return link.execute("SELECT count(*) FROM %s WHERE session_id = ?%s" % (table, only), (current,)).fetchone()[0]

                # Messages taken back (an undo) leave fewer than were sent.
                reset = current != session or count("message", "") < len(messages) or count("part", SHOWN) < len(parts)
                if reset:
                    session, messages, parts, since_message, since_part = current, {}, {}, 0, 0
                new_messages, since_message = changed(link, "message", "time_created", "", session, messages, since_message)
                new_parts, since_part = changed(link, "part", "message_id", SHOWN, session, parts, since_part)
                if reset or new_messages or new_parts:
                    body = json.dumps({"reset": reset, "session": session, "messages": new_messages, "parts": new_parts}, ensure_ascii=False).encode("utf-8", "replace")
                    send("D %d" % len(body), body)
                told_none = False
            seen = now
        finally:
            link.close()
    except sqlite3.Error:
        # Busy, or mid-replacement: look again shortly.
        time.sleep(1)
    time.sleep(0.4)
