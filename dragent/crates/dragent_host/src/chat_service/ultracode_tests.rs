//! Ultracode, from the app's side.

use super::*;

#[test]
fn ultracode_is_kept_and_asked_for_again_of_the_next_agent() {
    let rig = Rig::new();
    rig.touch("ultra");
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    let now = rig.chat(chat);
    assert!(now.more.can_ultracode && !now.more.ultracode, "{now:?}");

    rig.done(ChatRequest::SetUltracode { chat, on: true });
    assert!(rig.chat(chat).more.ultracode);
    rig.send(chat, "two");
    rig.wait_ends(chat, 2);
    assert_eq!(rig.agent_heard("ultracode"), vec!["ultracode true"]);

    // Another agent process doesn't know of it.
    let killed = rig.service_pid();
    kill(killed);
    wait_for("a new service", || {
        let _ = rig.chat(chat);
        rig.service().is_some_and(|service| service.pid != killed)
    });
    rig.send(chat, "three");
    rig.wait_ends(chat, 3);
    assert_eq!(rig.agent_heard("ultracode"), vec!["ultracode true", "ultracode true"]);

    rig.done(ChatRequest::SetUltracode { chat, on: false });
    assert!(!rig.chat(chat).more.ultracode);
}

#[test]
fn ultracode_is_refused_where_the_model_has_none() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    assert!(!rig.chat(chat).more.can_ultracode);
    assert!(rig.ask(ChatRequest::SetUltracode { chat, on: true }).is_err());
    assert!(!rig.chat(chat).more.ultracode && rig.agent_heard("ultracode").is_empty());
}
