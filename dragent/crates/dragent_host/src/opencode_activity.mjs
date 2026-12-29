// Invocation-local lifecycle bridge. Replaced at launch, never installed globally.
export const DragentSession = async ({ client }) => {
  const helper = __DRAGENT_HELPER_ARGS__;
  const roots = new Map();
  let selected = null;
  let last = null;
  let pending = Promise.resolve();
  // Reports keep their order but are never awaited by the caller: OpenCode
  // waits for a plugin's hooks, and launching the helper can take seconds.
  const enqueue = (fn) => {
    pending = pending.then(fn).catch(() => {});
  };
  const isRoot = async (id) => {
    if (!id) return false;
    if (roots.has(id)) return roots.get(id);
    const result = await client.session.get({ path: { id } });
    if (!result.data) return false;
    const root = !result.data.parentID;
    roots.set(id, root);
    return root;
  };
  const report = async (id, event, select = false) => {
    if (!(await isRoot(id))) return;
    if (select || !selected) { selected = id; last = null; }
    if (id !== selected || last === event) return;
    if (last === "Failed" && event === "Stop") return;
    if (last === "UserPromptSubmit" && event === "Start") return;
    const child = Bun.spawn({ cmd: helper,
      stdin: new TextEncoder().encode(JSON.stringify({ session_id: id, hook_event_name: event })),
      stdout: "ignore", stderr: "ignore" });
    if (await child.exited === 0) last = event;
  };
  // What the person has open goes with their message, out of their sight. An
  // answer that takes too long is left out: the message never waits for it.
  const tell = async (input, output) => {
    const message = output?.message?.id;
    if (!message || !(await isRoot(input.sessionID))) return;
    const child = Bun.spawn({ cmd: helper,
      stdin: new TextEncoder().encode(JSON.stringify({ session_id: input.sessionID, hook_event_name: "OpenNow" })),
      stdout: "pipe", stderr: "ignore" });
    const late = new Promise((done) => setTimeout(() => { child.kill(); done(""); }, 2500));
    const text = (await Promise.race([new Response(child.stdout).text(), late])).trim();
    if (text) output.parts.push({ id: `prt_${Date.now().toString(16)}${crypto.randomUUID().replaceAll("-", "").slice(0, 14)}`,
      sessionID: input.sessionID, messageID: message, type: "text", synthetic: true, text });
  };
  return {
    event: ({ event }) => enqueue(async () => {
      const p = event.properties || {};
      const id = p.sessionID || p.info?.id;
      if (event.type === "session.created") {
        roots.set(id, !p.info?.parentID);
        if (!selected) await report(id, "SessionStart", true);
      } else if (event.type === "tui.session.select") {
        await report(id, "SessionStart", true);
      } else if (event.type === "session.status") {
        if (p.status?.type === "idle") await report(id, "Stop");
        if (p.status?.type === "busy" || p.status?.type === "retry") await report(id, "Start");
      } else if (event.type === "session.idle") {
        await report(id, "Stop");
      } else if (event.type === "session.busy") {
        await report(id, "Start");
      } else if (event.type === "permission.asked" || event.type === "question.asked") {
        await report(id, "PermissionRequest");
      } else if (event.type === "permission.replied" || event.type === "question.replied" || event.type === "question.rejected") {
        await report(id, "Start");
      } else if (event.type === "session.error") {
        await report(id, "Failed");
      } else if (event.type === "session.deleted" && id === selected) {
        await report(id, "SessionEnd");
        selected = null;
        roots.delete(id);
      }
    }),
    "chat.message": async (input, output) => {
      enqueue(() => report(input.sessionID, "UserPromptSubmit", input.sessionID !== selected));
      await tell(input, output).catch(() => {});
    },
    "command.execute.before": (input) => enqueue(() => report(input.sessionID, "SessionStart", input.sessionID !== selected)),
    "permission.ask": (input, output) => {
      // Read now: OpenCode settles the status after the hook returns.
      if (output.status !== "ask") return;
      const id = input.sessionID;
      enqueue(() => report(id || selected, "PermissionRequest"));
    },
  };
};
