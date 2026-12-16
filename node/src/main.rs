//! H1 local pipe transport. One isolated lease, fixed local identity, no network listener.
mod fixture;
mod lan;
use aib_protocol::{Action, Fault, Grant, Reply, Request, Target, VERSION, admission};
use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const CAPS: [Action; 6] = [
    Action::Health,
    Action::Open,
    Action::Read,
    Action::Screenshot,
    Action::Draft,
    Action::Close,
];
const MAX_FRAME: u64 = 4096;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_millis() as u64)
}

fn local() -> Grant {
    Grant {
        target: Target {
            workspace: "local".into(),
            actor: "operator".into(),
            gateway: "local".into(),
            device: "node".into(),
            session: "trial".into(),
        },
        site: "fixture".into(),
        actions: CAPS.into(),
        expires_ms: now().saturating_add(3600000),
    }
}

#[derive(Default)]
struct Worker {
    page: Option<fixture::Fixture>,
    seen: HashMap<String, Request>,
}
impl Worker {
    async fn dispatch(&mut self, r: Request, g: &Grant) -> Result<String, Fault> {
        r.check(g, &CAPS, now())?;
        admission(&r, self.seen.get(&r.id))?;
        if self.seen.len() >= 4096 {
            return Err(Fault::Busy);
        }
        let action = r.action;
        let draft = r.draft.clone();
        let deadline = r.deadline_ms.min(g.expires_ms);
        self.seen.insert(r.id.clone(), r);
        match action {
            Action::Health => Ok(serde_json::to_string(&CAPS).unwrap()),
            Action::Draft => self
                .page
                .as_ref()
                .ok_or(Fault::Busy)?
                .draft(draft.as_ref().ok_or(Fault::Invalid)?, deadline)
                .await
                .map_err(|_| Fault::Browser),
            Action::Open => {
                if self.page.is_some() {
                    return Err(Fault::Busy);
                }
                self.page = Some(fixture::Fixture::open().await.map_err(|_| Fault::Browser)?);
                Ok("ready".into())
            }
            Action::Read => self
                .page
                .as_ref()
                .ok_or(Fault::Busy)?
                .read()
                .await
                .map_err(|_| Fault::Browser),
            Action::Screenshot => self
                .page
                .as_ref()
                .ok_or(Fault::Busy)?
                .screenshot()
                .await
                .map_err(|_| Fault::Browser),
            Action::Close => {
                self.close().await;
                Ok("closed".into())
            }
        }
    }
    async fn close(&mut self) {
        if let Some(page) = self.page.take() {
            page.close().await
        }
    }
}
async fn serve(worker: &mut Worker) -> std::io::Result<()> {
    let g = local();
    let mut input = BufReader::new(tokio::io::stdin());
    let mut output = tokio::io::stdout();
    loop {
        let mut buf = Vec::new();
        let n = (&mut input)
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut buf)
            .await?;
        if n == 0 || n as u64 > MAX_FRAME || buf.last() != Some(&b'\n') {
            break;
        }
        let (id, result) = match serde_json::from_slice::<Request>(&buf) {
            Ok(r) => (r.id.clone(), worker.dispatch(r, &g).await),
            Err(_) => (String::new(), Err(Fault::Invalid)),
        };
        let mut reply = serde_json::to_vec(&Reply {
            version: VERSION,
            id,
            result,
        })?;
        reply.push(b'\n');
        output.write_all(&reply).await?;
        output.flush().await?;
    }
    Ok(())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        anyhow::ensure!(
            args.len() == 2 && args[0] == "--listen",
            "usage: aib-node [--listen PRIVATE_IP:PORT]"
        );
        return lan::run(args[1].parse()?).await;
    }
    let mut worker = Worker::default();
    let result = serve(&mut worker).await;
    worker.close().await;
    Ok(result?)
}
