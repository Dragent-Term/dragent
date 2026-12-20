    use super::*;

    #[test]
    fn system_browser_entry_names_the_platforms_opener_for_each_shell() {
        use dragent_shell_hooks::ShellKind;
        let entry = |kind, os| system_browser_entry(kind, os);
        assert_eq!(entry(ShellKind::Zsh, "macos").as_deref(), Some("export BROWSER=open; "));
        assert_eq!(entry(ShellKind::Bash, "linux").as_deref(), Some("export BROWSER=xdg-open; "));
        assert_eq!(entry(ShellKind::Fish, "macos").as_deref(), Some("set -gx BROWSER open; "));
        assert_eq!(entry(ShellKind::Nu, "linux").as_deref(), Some("$env.BROWSER = 'xdg-open'; "));
        assert_eq!(entry(ShellKind::PowerShell, "macos").as_deref(), Some("$env:BROWSER = 'open'; "));
        // Windows: no BROWSER, so programs open the default browser.
        assert_eq!(
            entry(ShellKind::PowerShell, "windows").as_deref(),
            Some("Remove-Item Env:BROWSER -ErrorAction SilentlyContinue; ")
        );
        assert_eq!(entry(ShellKind::Bash, "windows").as_deref(), Some("unset BROWSER; "));
        assert_eq!(entry(ShellKind::Nu, "windows").as_deref(), Some("hide-env -i BROWSER; "));
        assert_eq!(entry(ShellKind::Other, "macos"), None); assert_eq!(entry(ShellKind::Cmd, "windows"), None);
        // Never Dragent's own launcher.
        for os in ["macos", "linux", "windows"] {
            for kind in [ShellKind::Zsh, ShellKind::Bash, ShellKind::Fish, ShellKind::PowerShell, ShellKind::Nu] {
                assert!(!entry(kind, os).unwrap().contains("dragent"));
            }
        }
    }


    #[test]
    fn every_spawn_that_waits_gets_its_turn() {
        let gate = Arc::new(SpawnGate::default());
        let spawns: Vec<_> = (0..40)
            .map(|_| {
                let gate = gate.clone();
                std::thread::spawn(move || {
                    let permit = gate.acquire().map(|permit| {
                        std::thread::sleep(Duration::from_millis(5));
                        drop(permit);
                    });
                    permit
                })
            })
            .collect();
        for spawn in spawns {
            spawn.join().unwrap().unwrap();
        }
        assert_eq!(gate.in_flight(), 0);
    }

    #[test]
    fn ring_push_snapshot_fidelity_and_cap() {
        let mut ring = ReplayBuffer::default();
        ring.push(b"hello ");
        ring.push(b"world");
        assert_eq!(ring.snapshot(), b"hello world");
        assert_eq!(ring.len(), 11);
        assert_eq!(ring.total(), 11);
        // Overflow evicts oldest first, total keeps counting.
        let big = vec![b'x'; REPLAY_CAP + 1000];
        ring.push(&big);
        assert_eq!(ring.len(), REPLAY_CAP);
        assert_eq!(ring.start(), 1011);
        assert_eq!(ring.total(), 11 + REPLAY_CAP as u64 + 1000);
        assert!(ring.snapshot().iter().all(|b| *b == b'x'));
    }

    #[test]
    fn tail_text_takes_bottom_lines_capped() {
        let mut ring = ReplayBuffer::default();
        for i in 0..10 {
            ring.push(format!("line-{i:02}\n").as_bytes());
        }
        let tail = ring.tail_text(Some(3));
        assert_eq!(tail, "line-07\nline-08\nline-09\n");
        // None returns everything (capped at READ_LINE_CAP).
        assert_eq!(ring.tail_text(None).lines().count(), 10);
        // Over-large requests clamp, never exceed the cap.
        let mut many = ReplayBuffer::default();
        for i in 0..(READ_LINE_CAP + 50) {
            many.push(format!("l{i}\n").as_bytes());
        }
        assert_eq!(many.tail_text(None).lines().count(), READ_LINE_CAP);
        assert_eq!(
            many.tail_text(Some(usize::MAX)).lines().count(),
            READ_LINE_CAP
        );
        assert_eq!(ring.tail_text(Some(0)), "");
    }

    #[test]
    fn read_since_slices_and_turnover_gap() {
        let mut ring = ReplayBuffer::default();
        ring.push(b"0123456789");
        let (data, base, total) = ring.read_since(0, 4);
        assert_eq!((data.as_slice(), base, total), (b"0123".as_slice(), 0, 10));
        let (data, base, total) = ring.read_since(8, 100);
        assert_eq!((data.as_slice(), base, total), (b"89".as_slice(), 8, 10));
        // Turnover: base jumps past a stale request.
        let big = vec![b'y'; REPLAY_CAP];
        ring.push(&big);
        let start = ring.start();
        assert!(start > 0);
        let (data, base, total) = ring.read_since(0, 10);
        assert_eq!(base, start);
        assert_eq!(data, vec![b'y'; 10]);
        assert_eq!(total, ring.total());
        // Offset past total clamps to total with empty data.
        let (data, base, total) = ring.read_since(u64::MAX, 10);
        assert!(data.is_empty());
        assert_eq!(base, total);
    }

    #[test]
    fn dims_validate_default_and_clamp() {
        assert_eq!(normalize_dims(0, 0), (80, 24));
        assert_eq!(normalize_dims(0, 40), (80, 40));
        assert_eq!(normalize_dims(100, 0), (100, 24));
        assert_eq!(normalize_dims(80, 24), (80, 24));
        assert_eq!(normalize_dims(5000, 9000), (1024, 1024));
        assert_eq!(normalize_dims(1024, 1024), (1024, 1024));
    }

    #[test]
    fn spawn_gate_enforces_max_and_times_out() {
        let gate = SpawnGate::default();
        let _a = gate.acquire().expect("slot 1");
        let _b = gate.acquire().expect("slot 2");
        let _c = gate.acquire().expect("slot 3");
        assert_eq!(gate.in_flight(), 3);
        assert!(gate.acquire_with(Duration::from_millis(50)).is_err());
        drop(_c);
        let _d = gate
            .acquire_with(Duration::from_secs(1))
            .expect("slot freed");
        assert_eq!(gate.in_flight(), 3);
    }

    #[test]
    fn held_startup_input_releases_on_prompt_or_at_the_deadline() {
        use std::time::Duration as StdDuration;
        // A prompt releases immediately, however fresh the shell is.
        assert!(startup_flush_due(true, StdDuration::ZERO));
        assert!(startup_flush_due(true, StdDuration::from_millis(1)));
        // Without one, input is held — but never past the deadline.
        assert!(!startup_flush_due(false, StdDuration::ZERO));
        assert!(!startup_flush_due(
            false,
            STARTUP_RELEASE_TIMEOUT - StdDuration::from_millis(1)
        ));
        assert!(startup_flush_due(false, STARTUP_RELEASE_TIMEOUT));
        assert!(startup_flush_due(
            false,
            STARTUP_RELEASE_TIMEOUT + StdDuration::from_secs(60)
        ));
        assert_eq!(STARTUP_RELEASE_TIMEOUT, StdDuration::from_secs(15));
    }
