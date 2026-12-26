//! Opt-in load test. A separate process writes the fixture so writer CPU
//! cannot be attributed to discovery. No provider home or daemon is used.
use super::*;

fn cpu() -> f64 {
    let mut time = std::mem::MaybeUninit::uninit();
    // SAFETY: clock_gettime initializes this timespec on success.
    unsafe {
        assert_eq!(
            libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, time.as_mut_ptr()),
            0
        );
        let t = time.assume_init();
        t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
    }
}

#[test]
#[ignore = "two 60s windows, synthetic metadata only, run alone in release mode"]
fn busy_finder_cpu() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let mut project = Project::new(&dir).unwrap();
    project.watch.insert(dir.clone());
    let repos: Vec<_> = (0..10)
        .map(|i| {
            let path = dir.join(format!("project{i}"));
            fs::create_dir_all(path.join(".git")).unwrap();
            fs::write(path.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
            let store = dir.join("projects").join(format!("store{i}"));
            fs::create_dir_all(&store).unwrap();
            let mut line =
                serde_json::json!({"type":"assistant","cwd":path,"padding":"a".repeat(900)})
                    .to_string();
            line.push('\n');
            let data = line.repeat(150);
            for n in 0..20 {
                fs::write(
                    store.join(format!("{n:04x}{i:04x}-7777-4444-aaaa-111111111111.jsonl")),
                    &data,
                )
                .unwrap();
            }
            path
        })
        .collect();
    assert_eq!(repos.len(), 10);
    let signal = Arc::new(Discovery::default());
    let mut sources = Sources::default();
    let mut scan = Scan::default();
    let mut watches = Watches::default();
    watches.sync(&signal, project.watch.clone());
    let writer=std::process::Command::new("python3").args(["-I","-c",r#"
import sqlite3,json,time,os,sys
db=sqlite3.connect('state_5.sqlite')
db.execute("pragma journal_mode=wal")
db.execute("create table threads(id text,cwd text,name text,git_branch text,source text,originator text,created_at_ms int,created_at int,updated_at_ms int,updated_at int,recency_at_ms int,archived int,agent_path text,agent_role text,attached_thread_parent_id text,thread_source text)")
for n in range(402):
 db.execute("insert into threads values (?,?,?,null,'cli',null,1,1,1,1,1,0,null,null,null,'user')",('%08x-3333-4444-aaaa-111111111111'%n,os.path.join(os.getcwd(),'project%d'%(n%10)),'Fixture%d'%n))
db.execute("alter table threads add rollout_path text")
db.commit()
files=[open('projects/store%d/0000%04x-7777-4444-aaaa-111111111111.jsonl'%(n,n),'a') for n in range(10)]
def record(i):return json.dumps(dict(type='ai-title',aiTitle='Fixture',cwd=os.path.join(os.getcwd(),'project%d'%i),padding='a'*900))+'\n'
for i,f in enumerate(files):
 line=record(i)
 f.write(line*140)
 f.flush()
print('ready',flush=True)
start=time.monotonic()
n=0
while time.monotonic()-start<121:
 for i,f in enumerate(files):
  f.write(record(i))
  f.flush()
 db.execute("update threads set updated_at_ms=? where rowid <= 2",(int(time.time()*1000),))
 db.commit()
 n+=1
 time.sleep(.05)
print(n)
"#]).current_dir(&dir).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut writer = writer;
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(writer.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "ready");
    #[cfg(target_os = "macos")]
    watches.arm(
        &signal,
        (0..10)
            .map(|i| {
                dir.join(format!(
                    "projects/store{i}/0000{i:04x}-7777-4444-aaaa-111111111111.jsonl"
                ))
            })
            .chain([dir.join("state_5.sqlite-wal")]),
    );
    signal.pending().watch_titles = true;
    let mut titles = codex::TitleIndex::default();
    let snapshot = |scan: &Scan, titles: &mut codex::TitleIndex| {
        let mut projection = scan.clone();
        for n in 0..2 {
            let key = format!("codex:{n:08x}-3333-4444-aaaa-111111111111");
            let row = projection.rows.get_mut(&key).unwrap();
            row.server_loaded = true;
            row.presence = FoundPresence::Idle;
            projection.pane_titles.insert(n, format!("Fixture{n}"));
            projection.panes.push(FoundPane {
                pty_id: n,
                tab_id: Some(n),
                leaf_id: Some(n),
                key: None,
                title_match: None,
                model: None,
                effort: None,
                context: None,
                active_at: 0,
                rollout: None,
                project_root: row.project_root.clone(),
                worktree: None,
                branch: row.checkout_branch.clone(),
            });
        }
        *titles = projection.display_titles(&dir).unwrap();
        assert!(projection.panes.iter().all(|p| p.title_match.is_some()));
        for n in 0..10 {
            let key = format!("claude:0000{n:04x}-7777-4444-aaaa-111111111111");
            projection.rows.get_mut(&key).unwrap().presence = FoundPresence::Working;
        }
        std::hint::black_box(search::Index::build(&projection));
        projection.snapshot(
            dir.to_string_lossy().into(),
            1000,
            millis(SystemTime::now()),
        )
    };
    let stream = StateStream::default();
    let hub = stream.test_hub();
    hub.open_window("main");
    hub.set_subscribed("main", TOPIC.into(), true).unwrap();
    let mut rev = 0;
    let mut publish = |change| {
        stream.publish_for("main", [(TOPIC, change)]);
        let response = hub.begin_poll("main", rev).unwrap().timeout().unwrap();
        assert_eq!(response.frames.len(), 1);
        assert_eq!(response.snapshot, rev == 0);
        if rev != 0 {
            assert!(matches!(response.frames[0].change, Change::Entities(_)));
        }
        rev = response.rev;
        serde_json::to_vec(&response).unwrap().len()
    };
    let mut last = FoundSessions::default();
    for pass in 0..6 {
        let started = Instant::now();
        sources
            .claude
            .saved(&dir.join("projects"), &mut project, &mut scan);
        sources.codex.content(&dir, &project, &mut scan);
        let snap = snapshot(&scan, &mut titles);
        assert_eq!(snap.projects.len(), 10);
        assert_eq!(snap.sessions.len(), 600);
        let full = snap.delta(&FoundSessions::default());
        let bytes = serde_json::to_vec(&full).unwrap().len();
        if pass == 0 {
            println!(
                "initial change bytes {bytes}, array snapshot {}, subscribed poll {}",
                serde_json::to_vec(&snap).unwrap().len(),
                publish(full)
            );
        }
        last = snap;
        println!("600 sessions pass {pass} {:?}", started.elapsed());
    }
    watches.sync(&signal, project.watch.clone());
    let run = async {
        for visible in [true, false] {
            if !visible {
                use futures_util::FutureExt;
                drop(std::mem::take(&mut watches));
                titles = codex::TitleIndex::default();
                *signal.pending() = Changes::default();
                // Timeout can interrupt the 100 ms coalescing sleep with
                // another notification already queued from the visible run.
                let queued = signal.dirty.notified().now_or_never().is_some();
                println!("notification pending at hide: {queued}");
            }
            let start = Instant::now();
            let start_cpu = cpu();
            let mut counts = (0, 0, 0);
            let mut sizes = Vec::new();
            let end = start + Duration::from_secs(60);
            while tokio::time::timeout_at(end, signal.wait(&mut sources.codex, false))
                .await
                .is_ok()
            {
                let batch = signal.pending().take_ready();
                assert!(!(batch.project || batch.registry || batch.jobs || batch.codex));
                counts.0 += batch.files.len();
                counts.1 += usize::from(batch.wal);
                counts.2 += 1;
                watches.rearm(&signal, &batch, Some(&dir));
                if batch.only_titles() && titles.unchanged(&dir) {
                    continue;
                }
                sources.content(&project, &mut scan, batch, Some(&dir));
                let snap = snapshot(&scan, &mut titles);
                if snap != last {
                    let change = snap.delta(&last);
                    assert!(matches!(change, Change::Entities(_)));
                    sizes.push(publish(change));
                    last = snap;
                }
            }
            let elapsed = start.elapsed().as_secs_f64();
            let used = cpu() - start_cpu;
            println!("visible={visible} elapsed={elapsed:.3}s cpu={used:.6}s one_core={:.5}% (transcripts,wal,wakes)={counts:?}",100.*used/elapsed);
            if visible {
                assert_eq!(last.sessions.len(), 600);
                println!("poll sizes {sizes:?}");
                assert!(!sizes.is_empty());
                assert!(counts.0 >= 100 && counts.1 >= 10);
            } else {
                assert_eq!(counts, (0, 0, 0));
                assert!(sizes.is_empty());
            }
        }
    };
    runtime().unwrap().block_on(run);
    assert!(writer.wait().unwrap().success());
    println!("writer batches {}", lines.next().unwrap().unwrap());
}
