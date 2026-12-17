//! Read the same archive as the launcher, without starting a browser.
use super::*;
use anyhow::ensure;
use base64::{Engine, engine::general_purpose::STANDARD};

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn task(s: &str) -> bool {
    s.len() <= 40
        && s.split_once('-')
            .is_some_and(|(a, b)| digits(a) && digits(b))
}

fn image(s: &str) -> bool {
    s.len() <= 36
        && s.split_once('-').is_some_and(|(n, tool)| {
            digits(n)
                && !tool.is_empty()
                && tool
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}

async fn fetch(name: &str, req: Value) -> Result<Value> {
    let v = match REMOTE_TARGET.get() {
        Some(r) => remote::call(r, name, req, REPLY_WAIT).await?,
        None => remote::evidence_op(req["op"].as_str().unwrap(), &req)?,
    };
    ensure!(
        v["ok"] == true,
        "{}",
        v["text"].as_str().unwrap_or("cannot read evidence")
    );
    Ok(v)
}

fn images(run: &str, log: &str) -> Vec<Value> {
    log.lines().filter_map(|line| {
        let row: Value = serde_json::from_str(line).ok()?;
        let stem = row["shot"].as_str()?.strip_suffix(".jpg")?;
        if !image(stem) {return None}
        Some(json!({"image_id":format!("{run}:{stem}"),"step":row["n"],"time_ms":row["t"],"tool":row["tool"],"ok":row["ok"]}))
    }).collect()
}

pub(super) async fn show(p: &args::Parsed, name: &str) -> Result<()> {
    let out = match p.pos.as_slice() {
        [op] if op == "list" => {
            let v = fetch(name, json!({"op":"evidence_runs"})).await?;
            let mut runs = v["runs"]
                .as_array()
                .ok_or_else(|| anyhow!("missing runs"))?
                .clone();
            runs.sort_by_key(|r| std::cmp::Reverse(r["started"].as_u64()));
            let tasks: Vec<_> = runs
                .iter()
                .take(40)
                .map(|r| json!({"task_id":r["run"],"started":r["started"],"steps":r["steps"]}))
                .collect();
            json!({"tasks":tasks})
        }
        [op, run] if op == "list" && task(run) => {
            let v = fetch(name, json!({"op":"evidence_steps","run":run})).await?;
            let log = v["text"].as_str().unwrap_or("");
            ensure!(!log.is_empty(), "no evidence for this task");
            json!({"task_id":run,"images":images(run,log)})
        }
        [op, id] if op == "get" => {
            let (run, stem) = id
                .split_once(':')
                .filter(|(r, s)| task(r) && image(s))
                .ok_or_else(|| anyhow!("invalid image_id"))?;
            let v = fetch(
                name,
                json!({"op":"evidence_shot","run":run,"file":format!("{stem}.jpg")}),
            )
            .await?;
            let data = v["data"].as_str().ok_or_else(|| anyhow!("missing image"))?;
            if !p.on.contains("json") {
                let path = save_picture(
                    &state_dir().join("shots"),
                    "evidence",
                    &STANDARD.decode(data)?,
                )
                .ok_or_else(|| anyhow!("cannot save image"))?;
                println!("[picture saved: {path}]");
                return Ok(());
            }
            json!({"image_id":id,"mime":"image/jpeg","base64":data})
        }
        _ => bail!("usage: aib evidence list [TASK_ID] | aib evidence get IMAGE_ID [--json]"),
    };
    println!("{out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_log() {
        let rows = images(
            "12-3",
            r#"{"shot":"0001-open.jpg","url":"secret","args":{"x":1}}
{"shot":null}
{"shot":"../foo.jpg"}
{"shot":"0002-../foo.jpg"}
{"partial""#,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["image_id"], "12-3:0001-open");
        assert!(rows[0].get("args").is_none() && rows[0].get("url").is_none());
        assert!(!task("12-../3") && !image("1-a:b") && !image("1-a\\b"));
    }
}
