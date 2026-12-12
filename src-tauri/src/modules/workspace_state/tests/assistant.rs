use super::*;
use serde_json::json;

fn workspace() -> Workspace {
    let mut model = Workspace::new();
    persistence::boot_workspace(
        &mut model,
        BootOptions {
            explicit_launch_dir: Some("/project".into()),
            launch_dir: None,
            home: None,
            restored_home: None,
            default_env: WorkspaceEnv::Local,
            now: 1.0,
        },
    )
    .unwrap();
    model
}

#[test]
fn private_and_stale_panes_never_reach_the_scrollback_reader() {
    let mut model = workspace();
    let env = WorkspaceEnv::Local;
    let space = current_space(&model, &env).unwrap().to_owned();
    let tab = model
        .apply(
            WorkspaceCommand::OpenTab {
                space_id: space.clone(),
                tab: OpenTab::Terminal {
                    cwd: None,
                    blocks: false,
                    private: true,
                },
                activate: true,
            },
            2.0,
        )
        .unwrap()
        .unwrap();
    let view = model.space_view(&space).unwrap();
    let TabKind::Terminal(terminal) = &view.tabs.iter().find(|item| item.id == tab).unwrap().kind
    else {
        panic!("expected terminal");
    };
    let leaf = terminal.active_leaf_id;
    let read = |_, _| panic!("private or stale terminal reached the reader");
    assert_eq!(
        read_terminal_tail(&model, &space, &env, None, read).unwrap(),
        json!({"private": true})
    );
    assert_eq!(
        read_terminal_tail(&model, &space, &env, Some((tab, leaf, 4)), read).unwrap(),
        json!({"private": true})
    );
    assert!(read_terminal_tail(&model, &space, &env, Some((tab, leaf + 1, 4)), read).is_err());
    assert!(read_terminal_tail(&model, "old-space", &env, None, read).is_err());
}

#[test]
fn managed_tail_rejects_a_move_to_another_space_in_the_same_environment() {
    let mut model = workspace();
    let env = WorkspaceEnv::Local;
    let origin = current_space(&model, &env).unwrap().to_owned();
    let TabKind::Terminal(terminal) = &model.spaces()[0].tabs[0].kind else {
        panic!("expected terminal");
    };
    let leaf = terminal.active_leaf_id;
    let tab = model.spaces()[0].tabs[0].id;
    let managed = Some((tab, leaf, 42));
    assert_eq!(
        read_terminal_tail(&model, &origin, &env, managed, |id, pty| {
            assert_eq!((id, pty), (leaf, Some(42)));
            Ok(Some("working".into()))
        })
        .unwrap(),
        json!({"output":"working"})
    );

    model
        .apply(
            WorkspaceCommand::CreateSpace {
                name: "Other project".into(),
                root: None,
                env: env.clone(),
            },
            2.0,
        )
        .unwrap();
    let target = model
        .spaces()
        .iter()
        .find(|space| space.meta.id != origin)
        .unwrap()
        .meta
        .id
        .clone();
    model
        .apply(
            WorkspaceCommand::MoveTab {
                tab_id: tab,
                target_space_id: target,
            },
            3.0,
        )
        .unwrap();

    assert!(read_terminal_tail(&model, &origin, &env, managed, |_, _| {
        panic!("moved terminal reached the reader")
    })
    .is_err());
}
