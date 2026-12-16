// Fixture helpers drafted by the local model (qwen-local), corrected and the tests rewritten by hand.
use super::*;
use crate::backend::ai::catalog::{AiService, Kind};
use crate::backend::ai::detect::{Answer, AnswerKind};
use crate::backend::ai::telemetry::attrib::{Attribution, Billing, ModelCall, Tool};
use crate::backend::ai::UsageKey;
use crate::backend::ai::hw::{Device, Residency, Status};
use crate::backend::ai::report::Task;

const S: i64 = 1_000_000_000;

fn svc(service: &str, location: Location, observed: bool) -> AiService {
    AiService {
        service: service.to_owned(),
        provider: service.to_owned(),
        kind: if location == Location::Cloud { Kind::Api } else { Kind::Engine },
        location,
        basis: if observed { "host name" } else { "port" },
        observed,
    }
}

fn usage(app: &str, service: &str, location: Location, observed: bool, bytes_in: u64, bytes_out: u64) -> Usage {
    Usage { key: UsageKey { app: app.to_owned(), service: svc(service, location, observed) }, bytes_in, bytes_out, first_unix: 0, last_unix: 0, observed }
}

#[allow(clippy::too_many_arguments)]
fn call(service: &str, agent: &str, model: &str, task: Option<&str>, inp: u64, out: u64, ok: bool, ts_s: i64) -> ModelCall {
    ModelCall {
        ts: ts_s * S,
        te: ts_s * S + S / 2,
        model: Some(model.to_owned()),
        inp,
        out,
        cached: 0,
        stated: (true, true, false),
        new_inp: inp,
        cost: Some(0.0),
        how: "local ($0 API)".to_owned(),
        attempt: 1,
        ok,
        query_source: None,
        span: None,
        parent: None,
        service: service.to_owned(),
        prompt: None,
        billing: Billing::Local,
        billing_detail: "local model".to_owned(),
        provider: "local".to_owned(),
        session: None,
        task: task.map(str::to_owned),
        agent: agent.to_owned(),
        answer: "task".to_owned(),
        after_tools: vec![],
        ignored_cost: None,
    }
}

fn tool(service: &str, agent: &str, name: &str, mcp: Option<&str>, ok: bool, ts_s: i64) -> Tool {
    Tool {
        ts: ts_s * S,
        te: ts_s * S + S / 10,
        name: name.to_owned(),
        ok,
        mcp_server: mcp.map(str::to_owned),
        service: service.to_owned(),
        agent: agent.to_owned(),
        span: None,
        parent: None,
        task: None,
    }
}

fn task(id: &str, program: Option<&str>, verdict: Option<&str>) -> Task {
    Task {
        id: id.to_owned(),
        name: None,
        agent: None,
        program: program.map(str::to_owned),
        start_unix_ms: 1_000_000,
        end_unix_ms: Some(1_010_000),
        exit_code: Some(0),
        verdict: Val::new(verdict.map(str::to_owned), Evidence::Observed, "test"),
        accepted: None,
        model_calls: 0,
        tokens_in: Val::new(None, Evidence::Reported, "test"),
        tokens_out: Val::new(None, Evidence::Reported, "test"),
        cost: vec![],
    }
}

fn status(devices: &[&str]) -> Status {
    Status {
        devices: devices.iter().map(|n| Device { hwid: None, name: (*n).to_owned(), collector: "test collector".into(), luid: None }).collect(),
        ..Status::default()
    }
}

fn answer(app: &str, service: AiService, start_s: i64, corroborated: Option<&str>, model: Option<&str>) -> AnswerRecord {
    AnswerRecord {
        app: app.to_owned(),
        service,
        answer: Answer { kind: AnswerKind::Streamed, start_us: start_s * 1_000_000, ttfb_ms: 100.0, duration_ms: 2000.0, request_bytes: 100, down_bytes: 1000, bursts: 3 },
        basis: "test",
        experimental: false,
        corroborated_by: corroborated.map(str::to_owned),
        tokens_in: None,
        tokens_out: None,
        model: model.map(str::to_owned),
        cost_usd: None,
        cost_basis: None,
        gpu_energy_j: None,
        energy_basis: "test",
    }
}

fn edge<'a>(g: &'a Graph, from: &str, to: &str, r: Relation) -> Option<&'a Edge> {
    g.edges.iter().find(|e| e.from == from && e.to == to && e.relation == r)
}

fn node<'a>(g: &'a Graph, id: &str) -> Option<&'a Node> {
    g.nodes.iter().find(|n| n.id == id)
}

fn graph(usage: &[Usage], answers: &[AnswerRecord], at: &Attribution, tasks: &[Task], hw: &Status, residency: &[Residency]) -> Graph {
    build(&Inputs { usage, answers, at, tasks, hw, residency, usage_bytes: true }, 0, 60)
}

#[test]
fn network_edges_carry_identification_evidence() {
    let u = [usage("claude", "Anthropic API", Location::Cloud, true, 1000, 200), usage("python", "Ollama", Location::Local, false, 50, 5)];
    let g = graph(&u, &[], &Attribution::default(), &[], &Status::default(), &[]);
    let e = edge(&g, "app:claude", "svc:cloud:Anthropic API", Relation::Reaches);
    assert_eq!(e.map(|e| (e.evidence, e.bytes)), Some((Evidence::Observed, Some(1200))));
    assert_eq!(edge(&g, "app:python", "svc:local:Ollama", Relation::Reaches).map(|e| e.evidence), Some(Evidence::Inferred));
    assert_eq!(edge(&g, "place:local", "svc:local:Ollama", Relation::Hosts).map(|e| e.evidence), Some(Evidence::Observed));
    assert!(node(&g, "place:cloud").is_some());
    // a task graph drops totals that are not about the task
    let g = build(&Inputs { usage: &u, answers: &[], at: &Attribution::default(), tasks: &[], hw: &Status::default(), residency: &[], usage_bytes: false }, 0, 60);
    assert_eq!(edge(&g, "app:claude", "svc:cloud:Anthropic API", Relation::Reaches).map(|e| e.bytes), Some(None));
}

#[test]
fn agent_calls_tools_and_subagents_are_reported() {
    let at = Attribution {
        calls: vec![call("claude-code", "main", "qwen", None, 100, 10, true, 1), call("claude-code", "subagent abc123", "qwen", None, 50, 5, false, 2)],
        tools: vec![
            tool("claude-code", "main", "Read", None, true, 1),
            tool("claude-code", "main", "mcp__invoice__price_check", Some("invoice"), true, 2),
            tool("claude-code", "main", "Agent", None, true, 2),
        ],
        ..Attribution::default()
    };
    let g = graph(&[], &[], &at, &[], &Status::default(), &[]);
    let c = edge(&g, "agent:claude-code", "model:qwen", Relation::Calls);
    assert_eq!(c.map(|e| (e.count, e.tokens, e.evidence)), Some((1, Some(110), Evidence::Reported)));
    assert!(edge(&g, "agent:claude-code", "agent:claude-code/subagent abc123", Relation::Spawns).is_some());
    assert_eq!(edge(&g, "agent:claude-code/subagent abc123", "model:qwen", Relation::Calls).map(|e| e.failed), Some(1));
    assert!(edge(&g, "agent:claude-code", "tool:mcp__invoice__price_check", Relation::Uses).is_some());
    assert!(edge(&g, "tool:mcp__invoice__price_check", "mcp:invoice", Relation::ProvidedBy).is_some());
    assert!(node(&g, "tool:Agent").is_none(), "the subagent tool is shown as the subagent");
    let m = node(&g, "model:qwen").map(|n| (n.metrics.calls, n.metrics.tokens_in, n.metrics.failed));
    assert_eq!(m, Some((Some(2), Some(150), Some(1))));
    assert_eq!(node(&g, "tool:mcp__invoice__price_check").map(|n| n.label.as_str()), Some("price_check"));
    // reported, never upgraded: nothing here claims to be observed
    assert!(g.edges.iter().all(|e| e.evidence == Evidence::Reported));
}

#[test]
fn gpu_is_linked_only_with_process_evidence() {
    let u = [usage("python", "Ollama", Location::Local, true, 10, 10)];
    let at = Attribution { calls: vec![call("claude-code", "main", "qwen", None, 1, 1, true, 1)], ..Attribution::default() };
    let hw = status(&["RTX"]);
    let g = graph(&u, &[], &at, &[], &hw, &[]);
    assert!(g.edges.iter().all(|e| e.relation != Relation::RunsOn));
    assert!(g.unavailable.iter().any(|x| x.contains("not linked to a GPU")));
    assert!(edge(&g, "place:local", "gpu:0", Relation::Hosts).is_some());
    let r = [Residency { name: "ollama".into(), parent: None, pid: 1, device: Some(0), first_ns: 0, last_ns: 1, max_util_pct: Some(40.0), max_dedicated_mb: Some(9000.0), basis: "per-process GPU counters" }];
    let g = graph(&u, &[], &at, &[], &hw, &r);
    assert_eq!(edge(&g, "svc:local:Ollama", "gpu:0", Relation::RunsOn).map(|e| e.evidence), Some(Evidence::Observed));
    assert!(g.edges.iter().filter(|e| e.relation == Relation::RunsOn).all(|e| !e.from.starts_with("model:")), "a model is never tied to a GPU");
    // a model runner started by the engine counts as the engine
    let r2 = [Residency { name: "llama-server".into(), parent: Some("ollama".into()), ..r[0].clone() }];
    let g = graph(&u, &[], &at, &[], &hw, &r2);
    assert!(edge(&g, "svc:local:Ollama", "gpu:0", Relation::RunsOn).is_some_and(|e| e.basis.contains("started by ollama")));
    assert!(node(&g, "svc:local:llama.cpp").is_none());
    // a device that isn't known stays unlinked rather than guessed
    let r = [Residency { device: Some(3), ..r[0].clone() }];
    let g = graph(&u, &[], &at, &[], &hw, &r);
    assert!(g.edges.iter().all(|e| e.relation != Relation::RunsOn));
}

#[test]
fn task_program_and_corroboration() {
    let at = Attribution { calls: vec![call("claude-code", "main", "qwen", Some("t1"), 1, 1, true, 1)], ..Attribution::default() };
    let t = [task("t1", Some("claude"), Some("VERIFIED both runs"))];
    let a = [answer("claude", svc("Ollama", Location::Local, true), 1, Some("claude-code"), Some("qwen"))];
    let g = graph(&[], &a, &at, &t, &Status::default(), &[]);
    assert_eq!(edge(&g, "agent:claude-code", "app:claude", Relation::RunsAs).map(|e| e.evidence), Some(Evidence::Observed), "the task launch outranks timing");
    assert_eq!(edge(&g, "model:qwen", "svc:local:Ollama", Relation::ServedBy).map(|e| e.evidence), Some(Evidence::Inferred));
    let n = node(&g, "agent:claude-code").map(|n| (n.metrics.tasks, n.metrics.verified));
    assert_eq!(n, Some((Some(1), Some(1))));
    // without the task, the same link is only inferred
    let g = graph(&[], &a, &at, &[], &Status::default(), &[]);
    assert_eq!(edge(&g, "agent:claude-code", "app:claude", Relation::RunsAs).map(|e| e.evidence), Some(Evidence::Inferred));
    // an answer nobody reported links nothing to an agent or model
    let a = [answer("claude", svc("Ollama", Location::Local, true), 1, None, None)];
    let g = graph(&[], &a, &Attribution::default(), &[], &Status::default(), &[]);
    assert!(g.edges.iter().all(|e| e.relation != Relation::RunsAs && e.relation != Relation::ServedBy));
}

#[test]
fn steps_are_ordered_and_scoped_to_the_task_program() {
    let t = task("t1", Some("claude"), Some("VERIFIED both runs"));
    let at = Attribution {
        calls: vec![call("claude-code", "main", "qwen", Some("t1"), 10, 2, true, 1002)],
        tools: vec![tool("claude-code", "main", "mcp__invoice__price_check", Some("invoice"), true, 1004)],
        ..Attribution::default()
    };
    let a = [answer("claude", svc("Ollama", Location::Local, true), 1002, None, None), answer("python", svc("Ollama", Location::Local, true), 1002, None, None)];
    let s = steps(&t, &[], &at, &a);
    let kinds: Vec<StepKind> = s.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, [StepKind::ModelCall, StepKind::Answer, StepKind::Tool, StepKind::Outcome]);
    assert_eq!(s[1].evidence, Evidence::Inferred);
    assert_eq!(s[2].nodes, ["agent:claude-code", "tool:mcp__invoice__price_check", "mcp:invoice"]);
    assert_eq!(s.last().map(|x| x.ok), Some(Some(true)));
    // no check: no outcome step, and nothing claims success
    let t = task("t1", Some("claude"), None);
    assert!(steps(&t, &[], &at, &a).iter().all(|x| x.kind != StepKind::Outcome));
}
