//! The AI relationship graph: who used which model, through which tools and MCP servers, served by
//! which engine or provider, on which machine and hardware, with tokens, costs and outcomes. One
//! platform-independent account built only from evidence the engine already holds:
//!
//! | Relation | From | Evidence |
//! |---|---|---|
//! | app reaches AI service | packets (host name, listening process or port) | observed / inferred |
//! | place hosts service | address class (loopback, private, public) | observed / inferred |
//! | agent calls model, uses tool, spawns subagent | agent telemetry (OTLP) and span parents | reported |
//! | tool provided by MCP server | tool naming or MCP attributes in telemetry | reported |
//! | agent runs as app | Trinetra started the program for a task | observed |
//! | agent runs as app, model served by service | a reported call matched a network answer (start within 2 s) | inferred |
//! | engine runs on GPU | per-process GPU counters or the driver's GPU process list | observed |
//!
//! Nothing else is linked: a model is never tied to a GPU, an agent never to an app, without one of
//! these. Whole-device GPU readings stay on the device; they are not attributed to a process or task.

use super::catalog::{self, Location};
use super::hw;
use super::report::{self, Evidence, Val};
use super::telemetry::{self, attrib};
use super::{AnswerRecord, Usage};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// This computer, your network, the cloud
    Place,
    App,
    Agent,
    Subagent,
    Model,
    Tool,
    McpServer,
    /// An inference engine or AI provider service
    Service,
    /// A GPU
    Device,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// app to AI service: network traffic
    Reaches,
    /// place to service or device
    Hosts,
    /// agent to the program it runs as
    RunsAs,
    /// agent to subagent
    Spawns,
    /// agent or subagent to model
    Calls,
    /// agent or subagent to tool
    Uses,
    /// tool to MCP server
    ProvidedBy,
    /// model to the engine or provider service that served it
    ServedBy,
    /// engine (or app) to the GPU its process used
    RunsOn,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Metrics {
    pub calls: Option<usize>,
    pub failed: Option<usize>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// By billing kind, never summed across kinds
    pub cost: Vec<attrib::CostKind>,
    pub bytes_in: Option<u64>,
    pub bytes_out: Option<u64>,
    /// Observed time in tool calls
    pub busy_ms: Option<f64>,
    /// Network answers (inferred from packet timing)
    pub answers: Option<usize>,
    pub tasks: Option<usize>,
    /// Tasks whose independent check passed
    pub verified: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fact {
    pub label: String,
    #[serde(flatten)]
    pub val: Val<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub location: Option<Location>,
    pub metrics: Metrics,
    pub facts: Vec<Fact>,
    pub last_unix_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub relation: Relation,
    pub evidence: Evidence,
    pub basis: String,
    /// Calls, uses or answers behind the relation (0 when it is structural)
    pub count: usize,
    pub failed: usize,
    pub tokens: Option<u64>,
    pub bytes: Option<u64>,
    pub ms: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Graph {
    pub generated_unix: i64,
    pub window_secs: i64,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub tasks: Vec<report::Task>,
    /// What could not be linked or measured here, and why
    pub unavailable: Vec<String>,
    pub notes: Vec<&'static str>,
}

/// Everything the graph is built from (all already collected by the engine).
pub struct Inputs<'a> {
    pub usage: &'a [Usage],
    pub answers: &'a [AnswerRecord],
    pub at: &'a attrib::Attribution,
    pub tasks: &'a [report::Task],
    pub hw: &'a hw::Status,
    pub residency: &'a [hw::Residency],
    /// Usage bytes are totals since the engine started: drop them (task graphs)
    pub usage_bytes: bool,
}

/// Nodes per kind kept in one graph (the rest are left out and counted in `unavailable`).
const MAX_PER_KIND: usize = 40;
const SUBAGENT_TOOLS: &[&str] = &["Agent", "Task"];

const fn rank(e: Evidence) -> u8 {
    match e {
        Evidence::Observed => 4,
        Evidence::Reported => 3,
        Evidence::Inferred => 2,
        Evidence::Estimated => 1,
        Evidence::Unknown => 0,
    }
}

#[must_use]
pub fn place_id(l: Location) -> &'static str {
    match l {
        Location::Local => "place:local",
        Location::Remote => "place:remote",
        Location::Cloud => "place:cloud",
    }
}

#[must_use]
pub fn service_id(l: Location, service: &str) -> String {
    format!("svc:{}:{service}", place_id(l).trim_start_matches("place:"))
}

#[must_use]
pub fn agent_id(service: &str, agent: &str) -> String {
    if agent == "main" { format!("agent:{service}") } else { format!("agent:{service}/{agent}") }
}

#[must_use]
pub fn model_id(model: Option<&str>) -> String {
    format!("model:{}", model.unwrap_or("(model not reported)"))
}

fn agent_label(service: &str) -> String {
    match service {
        "claude-code" => "Claude Code agent".into(),
        s if s.starts_with("codex") => "Codex agent".into(),
        "trinetra-browser" => "Browser AI".into(),
        "ollama-proxy" => "Ollama proxy".into(),
        s => s.to_owned(),
    }
}

fn tool_label(name: &str) -> String {
    name.strip_prefix("mcp__").and_then(|r| r.split_once("__")).map_or_else(|| name.to_owned(), |(_, t)| t.to_owned())
}

#[derive(Default)]
struct Builder {
    nodes: BTreeMap<String, Node>,
    edges: HashMap<(String, String, Relation), Edge>,
    calls_of: HashMap<String, Vec<attrib::ModelCall>>,
}

impl Builder {
    fn node(&mut self, id: &str, kind: NodeKind, label: &str) -> &mut Node {
        self.nodes.entry(id.to_owned()).or_insert_with(|| Node {
            id: id.to_owned(),
            kind,
            label: label.to_owned(),
            location: None,
            metrics: Metrics::default(),
            facts: vec![],
            last_unix_ms: None,
        })
    }

    fn place(&mut self, l: Location) {
        let label = match l {
            Location::Local => "This computer",
            Location::Remote => "Your network",
            Location::Cloud => "Cloud",
        };
        self.node(place_id(l), NodeKind::Place, label).location = Some(l);
    }

    fn service(&mut self, l: Location, service: &str, how: Evidence, basis: &str) -> String {
        self.place(l);
        let id = service_id(l, service);
        self.node(&id, NodeKind::Service, service).location = Some(l);
        let (ev, why) = match l {
            Location::Local => (Evidence::Observed, "on this machine (loopback connection or local process)".to_owned()),
            Location::Remote => (Evidence::Observed, "another machine on a private network address".to_owned()),
            Location::Cloud => (how, format!("a public service, identified by {basis}")),
        };
        self.edge(place_id(l), &id, Relation::Hosts, ev, &why, |_| {});
        id
    }

    fn edge(&mut self, from: &str, to: &str, relation: Relation, evidence: Evidence, basis: &str, f: impl FnOnce(&mut Edge)) {
        let e = self.edges.entry((from.to_owned(), to.to_owned(), relation)).or_insert_with(|| Edge {
            from: from.to_owned(),
            to: to.to_owned(),
            relation,
            evidence,
            basis: basis.to_owned(),
            count: 0,
            failed: 0,
            tokens: None,
            bytes: None,
            ms: None,
        });
        if rank(evidence) > rank(e.evidence) {
            e.evidence = evidence;
            basis.clone_into(&mut e.basis);
        }
        f(e);
    }
}

fn add(a: &mut Option<u64>, v: u64) {
    *a = Some(a.unwrap_or(0) + v);
}

fn bump(a: &mut Option<usize>) {
    *a = Some(a.unwrap_or(0) + 1);
}

fn latest(a: &mut Option<i64>, v: i64) {
    *a = Some(a.map_or(v, |x| x.max(v)));
}

/// Builds the graph from the engine's evidence. Pure: no I/O.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn build(i: &Inputs, generated_unix: i64, window_secs: i64) -> Graph {
    let mut b = Builder::default();
    let mut unavailable: Vec<String> = vec![];

    // network: apps reaching AI services
    for u in i.usage {
        let svc = &u.key.service;
        let ev = if u.observed { Evidence::Observed } else { Evidence::Inferred };
        let sid = b.service(svc.location, &svc.service, ev, svc.basis);
        let app_id = format!("app:{}", u.key.app);
        let last = i64::try_from(u.last_unix).unwrap_or(0) * 1000;
        {
            let app = b.node(&app_id, NodeKind::App, &u.key.app);
            latest(&mut app.last_unix_ms, last);
            if i.usage_bytes {
                add(&mut app.metrics.bytes_in, u.bytes_in);
                add(&mut app.metrics.bytes_out, u.bytes_out);
            }
        }
        {
            let s = b.node(&sid, NodeKind::Service, &svc.service);
            latest(&mut s.last_unix_ms, last);
            if i.usage_bytes {
                add(&mut s.metrics.bytes_in, u.bytes_in);
                add(&mut s.metrics.bytes_out, u.bytes_out);
            }
            if s.facts.is_empty() {
                s.facts.push(Fact { label: "Provider".into(), val: Val::new(Some(svc.provider.clone()), ev, format!("identified by {}", svc.basis)) });
            }
        }
        let bytes = i.usage_bytes.then_some(u.bytes_in + u.bytes_out);
        b.edge(&app_id, &sid, Relation::Reaches, ev, &format!("traffic from this app, service identified by {}", svc.basis), |e| {
            if let Some(x) = bytes {
                e.bytes = Some(e.bytes.unwrap_or(0) + x);
            }
        });
    }

    // network answers, and the reported calls that match them
    for a in i.answers {
        let ev = if a.service.observed { Evidence::Observed } else { Evidence::Inferred };
        let sid = b.service(a.service.location, &a.service.service, ev, a.service.basis);
        let app_id = format!("app:{}", a.app);
        let at = a.answer.start_us / 1000;
        latest(&mut b.node(&app_id, NodeKind::App, &a.app).last_unix_ms, at);
        bump(&mut b.node(&sid, NodeKind::Service, &a.service.service).metrics.answers);
        b.edge(&app_id, &sid, Relation::Reaches, Evidence::Inferred, "answers inferred from packet timing", |e| e.count += 1);
        if let Some(agent) = &a.corroborated_by {
            let aid = agent_id(agent, "main");
            b.node(&aid, NodeKind::Agent, &agent_label(agent));
            b.edge(&aid, &app_id, Relation::RunsAs, Evidence::Inferred, "a reported model call matched a network answer of this app (start within 2 s)", |e| e.count += 1);
            if a.model.is_some() {
                let mid = model_id(a.model.as_deref());
                b.node(&mid, NodeKind::Model, a.model.as_deref().unwrap_or("?"));
                b.edge(&mid, &sid, Relation::ServedBy, Evidence::Inferred, "a reported call to this model matched a network answer from this service (start within 2 s)", |e| e.count += 1);
            }
        }
    }

    // agent telemetry: model calls
    for c in &i.at.calls {
        let main = agent_id(&c.service, "main");
        b.node(&main, NodeKind::Agent, &agent_label(&c.service));
        let caller = agent_id(&c.service, &c.agent);
        if caller != main {
            b.node(&caller, NodeKind::Subagent, &c.agent);
            let basis = if c.agent.starts_with("subagent (") { "the call's query source names a subagent" } else { "span parents: the call runs under an Agent tool" };
            b.edge(&main, &caller, Relation::Spawns, Evidence::Reported, basis, |_| {});
        }
        let mid = model_id(c.model.as_deref());
        let te_ms = c.te / 1_000_000;
        for id in [&caller, &mid] {
            let n = b.nodes.get_mut(id.as_str());
            if let Some(n) = n {
                latest(&mut n.last_unix_ms, te_ms);
            }
        }
        {
            let m = b.node(&mid, NodeKind::Model, c.model.as_deref().unwrap_or("Model not reported"));
            latest(&mut m.last_unix_ms, te_ms);
            if c.billing == attrib::Billing::Local && !m.facts.iter().any(|f| f.label == "Runs") {
                m.facts.push(Fact { label: "Runs".into(), val: Val::new(Some("on a local or private-network engine".into()), Evidence::Reported, "the agent used a custom endpoint for a non-cloud model") });
            }
        }
        for id in [caller.clone(), mid.clone()] {
            b.calls_of.entry(id).or_default().push(c.clone());
        }
        b.edge(&caller, &mid, Relation::Calls, Evidence::Reported, "model calls reported by the agent", |e| {
            e.count += 1;
            e.failed += usize::from(!c.ok);
            e.tokens = [e.tokens, c.known_in(), c.known_out()].into_iter().flatten().reduce(|a, b| a + b);
            #[allow(clippy::cast_precision_loss)]
            let ms = (c.te - c.ts) as f64 / 1e6;
            e.ms = Some(e.ms.unwrap_or(0.0) + ms);
        });
    }

    // tools and MCP servers
    for t in &i.at.tools {
        if SUBAGENT_TOOLS.contains(&t.name.as_str()) {
            continue; // shown as the subagent it started
        }
        let main = agent_id(&t.service, "main");
        b.node(&main, NodeKind::Agent, &agent_label(&t.service));
        let caller = agent_id(&t.service, &t.agent);
        if caller != main {
            b.node(&caller, NodeKind::Subagent, &t.agent);
            b.edge(&main, &caller, Relation::Spawns, Evidence::Reported, "span parents: the tool runs under an Agent tool", |_| {});
        }
        let tid = format!("tool:{}", t.name);
        #[allow(clippy::cast_precision_loss)]
        let ms = (t.te - t.ts) as f64 / 1e6;
        {
            let n = b.node(&tid, NodeKind::Tool, &tool_label(&t.name));
            bump(&mut n.metrics.calls);
            n.metrics.failed = Some(n.metrics.failed.unwrap_or(0) + usize::from(!t.ok));
            n.metrics.busy_ms = Some(n.metrics.busy_ms.unwrap_or(0.0) + ms);
            latest(&mut n.last_unix_ms, t.te / 1_000_000);
        }
        b.edge(&caller, &tid, Relation::Uses, Evidence::Reported, "tool calls reported by the agent", |e| {
            e.count += 1;
            e.failed += usize::from(!t.ok);
            e.ms = Some(e.ms.unwrap_or(0.0) + ms);
        });
        if let Some(server) = &t.mcp_server {
            let sid = format!("mcp:{server}");
            {
                let n = b.node(&sid, NodeKind::McpServer, server);
                bump(&mut n.metrics.calls);
                n.metrics.failed = Some(n.metrics.failed.unwrap_or(0) + usize::from(!t.ok));
                n.metrics.busy_ms = Some(n.metrics.busy_ms.unwrap_or(0.0) + ms);
                latest(&mut n.last_unix_ms, t.te / 1_000_000);
            }
            b.edge(&tid, &sid, Relation::ProvidedBy, Evidence::Reported, "MCP tool name or MCP attributes in the agent's telemetry", |e| e.count += 1);
        }
    }

    // call metrics for agents and models (cost kinds stay separate)
    for (id, calls) in std::mem::take(&mut b.calls_of) {
        if let Some(n) = b.nodes.get_mut(&id) {
            n.metrics.calls = Some(calls.len());
            n.metrics.failed = Some(calls.iter().filter(|c| !c.ok).count());
            n.metrics.tokens_in = attrib::sum_known(&calls, attrib::ModelCall::known_in);
            n.metrics.tokens_out = attrib::sum_known(&calls, attrib::ModelCall::known_out);
            n.metrics.cost = attrib::cost_kinds(&calls);
        }
    }

    // tasks: the program Trinetra started, and the outcome
    for t in i.tasks {
        let services: HashSet<&str> = i.at.calls.iter().filter(|c| c.task.as_deref() == Some(t.id.as_str())).map(|c| c.service.as_str()).collect();
        let passed = t.verdict.value.as_deref().is_some_and(|v| v.starts_with("VERIFIED"));
        for s in services {
            let aid = agent_id(s, "main");
            {
                let n = b.node(&aid, NodeKind::Agent, &agent_label(s));
                bump(&mut n.metrics.tasks);
                n.metrics.verified = Some(n.metrics.verified.unwrap_or(0) + usize::from(passed));
            }
            if let Some(p) = &t.program {
                let app_id = format!("app:{p}");
                b.node(&app_id, NodeKind::App, p);
                b.edge(&aid, &app_id, Relation::RunsAs, Evidence::Observed, "Trinetra started this program for the task", |e| e.count += 1);
            }
        }
    }

    // hardware: devices on this machine, and AI processes seen on them
    if !i.hw.devices.is_empty() {
        b.place(Location::Local);
    }
    for (k, d) in i.hw.devices.iter().enumerate() {
        let id = format!("gpu:{k}");
        let s = i.hw.latest.iter().find(|g| g.device == k);
        let fact = |label: &str, v: Option<f64>, unit: &str| Fact {
            label: label.into(),
            val: Val::new(v.map(|x| format!("{x:.0} {unit}")), Evidence::Observed, if v.is_some() { format!("whole device, from {}", d.collector) } else if i.usage_bytes { format!("not reported by {}", d.collector) } else { "not kept here for past periods".into() }),
        };
        let facts = vec![
            fact("Use", s.and_then(|g| g.util_pct), "%"),
            fact("Memory in use", s.and_then(|g| g.mem_used_mb), "MB"),
            fact("Power", s.and_then(|g| g.power_w), "W"),
        ];
        {
            let n = b.node(&id, NodeKind::Device, &d.name);
            n.location = Some(Location::Local);
            n.facts = facts;
            n.last_unix_ms = s.map(|g| g.ts_ns / 1_000_000);
        }
        b.edge(place_id(Location::Local), &id, Relation::Hosts, Evidence::Observed, &format!("a GPU of this machine ({})", d.collector), |_| {});
    }
    for r in i.residency {
        // an engine's model runner (Ollama starts llama-server) belongs to the engine that started it
        let by_parent = r.parent.as_deref().and_then(catalog::engine_of_process);
        let who = match (&by_parent, &r.parent) {
            (Some(_), Some(p)) => format!("{} (started by {p})", r.name),
            _ => r.name.clone(),
        };
        let from = if let Some(engine) = by_parent.or_else(|| catalog::engine_of_process(&r.name)) {
            b.service(Location::Local, &engine, Evidence::Observed, "its process")
        } else {
            let id = format!("app:{}", r.name);
            b.node(&id, NodeKind::App, &r.name);
            id
        };
        let use_ = match (r.max_util_pct, r.max_dedicated_mb) {
            (Some(u), Some(m)) => format!("up to {u:.0}% and {m:.0} MB"),
            (Some(u), None) => format!("up to {u:.0}%"),
            (None, Some(m)) => format!("{m:.0} MB"),
            (None, None) => "held GPU resources".into(),
        };
        // seen before and after a past period, not in it: inferred
        let inside = |ns: i64| (generated_unix - window_secs..generated_unix).contains(&(ns / 1_000_000_000));
        let ev = if i.usage_bytes || inside(r.first_ns) || inside(r.last_ns) { Evidence::Observed } else { Evidence::Inferred };
        match r.device.filter(|d| *d < i.hw.devices.len()) {
            Some(d) => b.edge(&from, &format!("gpu:{d}"), Relation::RunsOn, ev, &format!("{}: process {who} used {use_}", r.basis), |e| e.count += 1),
            None => b.node(&from, NodeKind::Service, &r.name).facts.push(Fact {
                label: "GPU".into(),
                val: Val::new(Some(format!("process {who} uses a GPU")), ev, format!("{} (which device is not reported)", r.basis)),
            }),
        }
    }
    if !i.hw.devices.is_empty() && i.residency.is_empty() {
        unavailable.push("No AI process was seen on a GPU in this window, or this system does not report GPU use per process: engines are not linked to a GPU".into());
    }
    unavailable.extend(i.hw.unavailable.iter().cloned());

    // bound the size: keep the busiest nodes of each kind
    let weight = |n: &Node| n.metrics.calls.unwrap_or(0) as u64 * 1_000_000 + n.metrics.bytes_in.unwrap_or(0) + n.metrics.bytes_out.unwrap_or(0) + n.metrics.answers.unwrap_or(0) as u64;
    let mut by_kind: BTreeMap<NodeKind, Vec<&Node>> = BTreeMap::new();
    for n in b.nodes.values() {
        by_kind.entry(n.kind).or_default().push(n);
    }
    let mut drop: HashSet<String> = HashSet::new();
    for (kind, mut v) in by_kind {
        if v.len() > MAX_PER_KIND {
            v.sort_by_key(|n| std::cmp::Reverse(weight(n)));
            unavailable.push(format!("{} more {kind:?} nodes not shown (graph size limit)", v.len() - MAX_PER_KIND));
            drop.extend(v[MAX_PER_KIND..].iter().map(|n| n.id.clone()));
        }
    }
    let nodes: Vec<Node> = b.nodes.into_values().filter(|n| !drop.contains(&n.id)).collect();
    let mut edges: Vec<Edge> = b.edges.into_values().filter(|e| !drop.contains(&e.from) && !drop.contains(&e.to)).collect();
    edges.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
    Graph {
        generated_unix,
        window_secs,
        nodes,
        edges,
        tasks: i.tasks.to_vec(),
        unavailable,
        notes: vec![
            "every relation states its evidence: observed here, reported by the AI software, or inferred from timing",
            "GPU readings are whole-device; a model or task is never tied to a GPU without per-process evidence",
            "costs stay separate by billing kind (charged, subscription value, local, unknown)",
            "no prompt or response content is collected",
        ],
    }
}

/// Records read for one graph (bounds the work).
pub(crate) const MAX_RECORDS: i64 = 20_000;

pub(crate) fn read(since_ns: i64, task: Option<&str>) -> Result<(attrib::Attribution, Vec<report::Task>), String> {
    let db = super::db_path().ok_or("no data directory (telemetry kept in memory only)")?;
    let store = telemetry::Store::open(&db).map_err(|e| e.to_string())?;
    let recs = store.records(since_ns, task, MAX_RECORDS).map_err(|e| e.to_string())?;
    let at = attrib::attribute(&recs);
    let tasks = report::tasks(&store, &at, if task.is_some() { 0 } else { since_ns }, task)?;
    Ok((at, tasks))
}

/// The graph of the last `window_secs`. None when the engine is not running.
#[must_use]
pub fn graph(window_secs: i64) -> Option<Graph> {
    let snap = super::snapshot()?;
    let now = jiff::Timestamp::now().as_second();
    let since = now - window_secs.max(60);
    let usage: Vec<Usage> = snap.usage.into_iter().filter(|u| i64::try_from(u.last_unix).unwrap_or(0) >= since).collect();
    let answers: Vec<AnswerRecord> = snap.answers.into_iter().filter(|a| a.answer.start_us / 1_000_000 >= since).collect();
    let (at, tasks, err) = match read(since * 1_000_000_000, None) {
        Ok((a, t)) => (a, t, None),
        Err(e) => (attrib::Attribution::default(), vec![], Some(e)),
    };
    let hw = hw::snapshot();
    let residency: Vec<hw::Residency> = hw::residency().into_iter().filter(|r| r.last_ns / 1_000_000_000 >= since).collect();
    let mut g = build(&Inputs { usage: &usage, answers: &answers, at: &at, tasks: &tasks, hw: &hw, residency: &residency, usage_bytes: true }, now, now - since);
    if let Some(e) = err {
        g.unavailable.insert(0, format!("agent telemetry unavailable: {e}"));
    }
    Some(g)
}

/// The graph of a past period. What only describes the present (a GPU's use now, traffic totals
/// since the start) is left out: unknown for that period. None when the engine is not running.
#[must_use]
pub fn graph_between(from: i64, to: i64) -> Option<Graph> {
    let snap = super::snapshot()?;
    let (from_ms, to_ms) = (from * 1000, to * 1000);
    let held = |a: &AnswerRecord| (from_ms..to_ms).contains(&(a.answer.start_us / 1000));
    // before the oldest in memory (an earlier start of Trinetra, or dropped since): from the store
    let oldest_ms = snap.answers.iter().map(|a| a.answer.start_us / 1000).min().unwrap_or(i64::MAX);
    let mut answers: Vec<AnswerRecord> = snap.answers.into_iter().filter(held).collect();
    if oldest_ms > from_ms
        && let Some(db) = super::db_path()
    {
        answers.extend(stored_answers(&db, None, from_ms, to_ms).into_iter().filter(|a| held(a) && a.answer.start_us / 1000 < oldest_ms));
    }
    let within = |t: u64| (from..to).contains(&i64::try_from(t).unwrap_or(0));
    let usage: Vec<Usage> = snap
        .usage
        .into_iter()
        .filter(|u| i64::try_from(u.first_unix).unwrap_or(0) < to && i64::try_from(u.last_unix).unwrap_or(0) >= from)
        // seen before and after the period, not in it: that it was used in between is inferred
        // last used after the period: when in it is unknown (0, taken out below), not "just now"
        .map(|u| Usage { observed: u.observed && (within(u.first_unix) || within(u.last_unix)), last_unix: if within(u.last_unix) { u.last_unix } else { 0 }, ..u })
        .collect();
    let read = || -> Result<(attrib::Attribution, Vec<report::Task>), String> {
        let db = super::db_path().ok_or("no data directory (telemetry kept in memory only)")?;
        let store = telemetry::Store::open(&db).map_err(|e| e.to_string())?;
        let mut recs = store.records(from * 1_000_000_000, None, MAX_RECORDS).map_err(|e| e.to_string())?;
        recs.retain(|r| r.ts_ns < to * 1_000_000_000);
        let at = attrib::attribute(&recs);
        let mut tasks = report::tasks(&store, &at, from * 1_000_000_000, None)?;
        tasks.retain(|t| t.start_unix_ms < to_ms);
        Ok((at, tasks))
    };
    let (at, tasks, err) = match read() {
        Ok((a, t)) => (a, t, None),
        Err(e) => (attrib::Attribution::default(), vec![], Some(e)),
    };
    let mut hw = hw::snapshot();
    hw.latest.clear();
    let residency: Vec<hw::Residency> = hw::residency().into_iter().filter(|r| r.first_ns / 1_000_000 < to_ms && r.last_ns / 1_000_000 >= from_ms)
        // the highest use is of its whole life, not of the period
        .map(|r| hw::Residency { max_util_pct: None, max_dedicated_mb: None, ..r })
        .collect();
    let mut g = build(&Inputs { usage: &usage, answers: &answers, at: &at, tasks: &tasks, hw: &hw, residency: &residency, usage_bytes: false }, to, to - from);
    for n in &mut g.nodes {
        n.last_unix_ms = n.last_unix_ms.filter(|t| *t > 0);
    }
    if let Some(e) = err {
        g.unavailable.insert(0, format!("agent telemetry unavailable: {e}"));
    }
    Some(g)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Turn,
    ModelCall,
    Tool,
    /// Waiting for a permission decision
    Waiting,
    /// A network answer (packet timing) of the task's program
    Answer,
    /// The independent check after the task
    Outcome,
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub id: String,
    pub parent: Option<String>,
    pub kind: StepKind,
    pub label: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub ok: Option<bool>,
    /// Graph nodes this step involves, caller first
    pub nodes: Vec<String>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub cost_usd: Option<f64>,
    pub cost_basis: Option<String>,
    pub evidence: Evidence,
    /// The Trinetra task it belongs to, when it ran under one
    pub task: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GpuPoint {
    pub t_ms: i64,
    /// Graph node of the device, when it is one of this run's devices
    pub node: Option<String>,
    pub name: String,
    pub util_pct: Option<f64>,
    pub power_w: Option<f64>,
    pub mem_used_mb: Option<f64>,
    /// Temperature (°C); per minute: the minute's maximum
    pub temp_c: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Replay {
    pub task: report::Task,
    pub start_ms: i64,
    pub end_ms: i64,
    pub steps: Vec<Step>,
    pub gpu: Vec<GpuPoint>,
    /// What the GPU points are (resolution, whole device), or why there are none
    pub gpu_basis: String,
    pub graph: Graph,
}

const MAX_STEPS: usize = 2_000;

/// Steps of a task in time order, from its reported calls, tools and spans, its program's network
/// answers and its outcome. Pure.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn steps(task: &report::Task, recs: &[telemetry::Record], at: &attrib::Attribution, answers: &[AnswerRecord]) -> Vec<Step> {
    let end = task.end_unix_ms.unwrap_or(task.start_unix_ms);
    let mut out = trace_steps(recs, at);
    for (k, a) in answers.iter().enumerate() {
        if task.program.as_deref() != Some(a.app.as_str()) {
            continue;
        }
        if let Some(mut st) = answer_step(k, a)
            && st.end_ms >= task.start_unix_ms
            && st.start_ms <= end
        {
            st.task = Some(task.id.clone());
            out.push(st);
        }
    }
    if let Some(v) = &task.verdict.value {
        out.push(Step {
            id: "outcome".into(),
            parent: None,
            kind: StepKind::Outcome,
            label: v.clone(),
            start_ms: end,
            end_ms: end,
            ok: Some(v.starts_with("VERIFIED")),
            nodes: vec![],
            tokens_in: None,
            tokens_out: None,
            cost_usd: None,
            cost_basis: None,
            evidence: task.verdict.evidence,
            task: Some(task.id.clone()),
        });
    }
    out.sort_by_key(|s| (s.start_ms, s.end_ms));
    out.truncate(MAX_STEPS);
    out
}

/// Steps reported by agent telemetry: turns, permission waits, model calls and tool calls. Pure.
#[must_use]
pub fn trace_steps(recs: &[telemetry::Record], at: &attrib::Attribution) -> Vec<Step> {
    let mut out: Vec<Step> = vec![];
    let mut turn = 0;
    let mut sorted: Vec<&telemetry::Record> = recs.iter().filter(|r| r.kind == "span").collect();
    sorted.sort_by_key(|r| r.ts_ns);
    for r in sorted {
        let (kind, label) = match r.name.as_str() {
            "claude_code.interaction" | "session_task.turn" => {
                turn += 1;
                (StepKind::Turn, format!("Turn {turn}"))
            }
            "claude_code.tool.blocked_on_user" => (StepKind::Waiting, "Permission check".to_owned()),
            _ => continue,
        };
        let agent = agent_id(&r.service, "main");
        out.push(Step {
            id: r.span_id.clone().unwrap_or_else(|| format!("span{}", out.len())),
            parent: r.parent_id.clone(),
            kind,
            label,
            start_ms: r.ts_ns / 1_000_000,
            end_ms: r.end_ns.unwrap_or(r.ts_ns) / 1_000_000,
            ok: None,
            nodes: vec![agent],
            tokens_in: None,
            tokens_out: None,
            cost_usd: None,
            cost_basis: None,
            evidence: Evidence::Reported,
            task: r.task_id.clone(),
        });
    }
    for (k, c) in at.calls.iter().enumerate() {
        out.push(Step {
            id: c.span.clone().unwrap_or_else(|| format!("call{k}")),
            parent: c.parent.clone(),
            kind: StepKind::ModelCall,
            label: c.model.clone().unwrap_or_else(|| "Model not reported".into()),
            start_ms: c.ts / 1_000_000,
            end_ms: c.te / 1_000_000,
            ok: Some(c.ok),
            nodes: vec![agent_id(&c.service, &c.agent), model_id(c.model.as_deref())],
            tokens_in: c.known_in(),
            tokens_out: c.known_out(),
            cost_usd: c.cost,
            cost_basis: Some(c.how.clone()),
            evidence: Evidence::Reported,
            task: c.task.clone(),
        });
    }
    for (k, t) in at.tools.iter().enumerate() {
        let mut nodes = vec![agent_id(&t.service, &t.agent)];
        if !SUBAGENT_TOOLS.contains(&t.name.as_str()) {
            nodes.push(format!("tool:{}", t.name));
        }
        if let Some(s) = &t.mcp_server {
            nodes.push(format!("mcp:{s}"));
        }
        out.push(Step {
            id: t.span.clone().unwrap_or_else(|| format!("tool{k}")),
            parent: t.parent.clone(),
            kind: StepKind::Tool,
            label: tool_label(&t.name),
            start_ms: t.ts / 1_000_000,
            end_ms: t.te / 1_000_000,
            ok: Some(t.ok),
            nodes,
            tokens_in: None,
            tokens_out: None,
            cost_usd: None,
            cost_basis: None,
            evidence: Evidence::Reported,
            task: t.task.clone(),
        });
    }
    out
}

/// A network answer (packet timing) as a step: inferred.
#[must_use]
pub fn answer_step(k: usize, a: &AnswerRecord) -> Option<Step> {
    {
        let start = a.answer.start_us / 1000;
        #[allow(clippy::cast_possible_truncation)]
        let dur = a.answer.duration_ms as i64;
        Some(Step {
            id: format!("answer{k}"),
            parent: None,
            kind: StepKind::Answer,
            label: format!("Network answer from {}", a.service.service),
            start_ms: start,
            end_ms: start + dur,
            ok: None,
            nodes: vec![format!("app:{}", a.app), service_id(a.service.location, &a.service.service)],
            tokens_in: None,
            tokens_out: None,
            cost_usd: None,
            cost_basis: None,
            evidence: Evidence::Inferred,
            task: None,
        })
    }
}

/// GPU readings over a range: the in-memory samples where they reach, per-minute averages from
/// storage before that.
pub(crate) fn gpu_points(t0_ms: i64, t1_ms: i64, hw: &hw::Status) -> (Vec<GpuPoint>, String) {
    let node_of = |name: &str| hw.devices.iter().position(|d| d.name == name).map(|k| format!("gpu:{k}"));
    let ring = hw::samples_between((t0_ms - 5_000) * 1_000_000, (t1_ms + 5_000) * 1_000_000);
    let first_ring = ring.first().map_or(i64::MAX, |g| g.ts_ns / 1_000_000);
    let mut pts: Vec<GpuPoint> = vec![];
    let mut minutes = false;
    if first_ring > t0_ms + 60_000
        && let Some(db) = super::db_path()
    {
        let rows = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|c| {
            let mut st = c.prepare("select minute, name, util_avg, power_avg_w, mem_max_mb, temp_max_c from hw_minute where minute >= ?1 and minute <= ?2 order by minute limit 6000")?;
            let v = st
                .query_map(rusqlite::params![t0_ms / 60_000 - 1, (first_ring.min(t1_ms)) / 60_000], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, Option<f64>>(3)?, r.get::<_, Option<f64>>(4)?, r.get::<_, Option<f64>>(5)?))
                })?
                .flatten()
                .collect::<Vec<_>>();
            Ok(v)
        });
        for (m, name, u, p, mem, temp) in rows.unwrap_or_default() {
            let t = m * 60_000 + 30_000;
            if t < first_ring {
                minutes = true;
                pts.push(GpuPoint { t_ms: t, node: node_of(&name), name, util_pct: u, power_w: p, mem_used_mb: mem, temp_c: temp });
            }
        }
    }
    let recent = !ring.is_empty();
    pts.extend(ring.iter().map(|g| GpuPoint {
        t_ms: g.ts_ns / 1_000_000,
        node: Some(format!("gpu:{}", g.device)),
        name: hw.devices.get(g.device).map_or_else(|| "GPU".into(), |d| d.name.clone()),
        util_pct: g.util_pct,
        power_w: g.power_w,
        mem_used_mb: g.mem_used_mb,
        temp_c: g.temp_c,
    }));
    let basis = match (recent, minutes) {
        (true, false) => format!("observed every {}–{} s (adaptive), whole device (includes any other GPU work)", hw::PERIOD.as_secs(), hw::BACKGROUND_PERIOD.as_secs()),
        (true, true) => "observed: per-minute averages, then samples every few seconds for the most recent part; whole device".into(),
        (false, true) => "observed per-minute averages, whole device (the recent samples are no longer in memory)".into(),
        (false, false) => "unknown: no GPU readings cover this range (no GPU collector, or Trinetra was not running)".into(),
    };
    (pts, basis)
}

/// Network answers of `app` stored between two times (ms). Timing only: whether native telemetry
/// corroborated them is not stored.
pub(crate) fn stored_answers(db: &std::path::Path, app: Option<&str>, t0_ms: i64, t1_ms: i64) -> Vec<AnswerRecord> {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return vec![] };
    let Ok(mut st) = c.prepare(
        "select start_us, service, provider, location, ttfb_ms, duration_ms, request_bytes, down_bytes, bursts, app from answer
         where (?1 is null or app = ?1) and start_us >= ?2 and start_us <= ?3 order by start_us limit 2000",
    ) else {
        return vec![];
    };
    let rows = st.query_map(rusqlite::params![app, t0_ms * 1000, t1_ms * 1000], |r| {
        let location = match r.get::<_, String>(3)?.as_str() {
            "local" => Location::Local,
            "remote" => Location::Remote,
            _ => Location::Cloud,
        };
        Ok(AnswerRecord {
            app: r.get(9)?,
            service: catalog::AiService {
                service: r.get(1)?,
                provider: r.get(2)?,
                kind: if location == Location::Cloud { catalog::Kind::Api } else { catalog::Kind::Engine },
                location,
                basis: "stored answer",
                observed: location != Location::Cloud,
            },
            answer: super::detect::Answer {
                kind: super::detect::AnswerKind::Streamed,
                start_us: r.get(0)?,
                ttfb_ms: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
                duration_ms: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                request_bytes: u64::try_from(r.get::<_, Option<i64>>(6)?.unwrap_or(0)).unwrap_or(0),
                down_bytes: u64::try_from(r.get::<_, Option<i64>>(7)?.unwrap_or(0)).unwrap_or(0),
                bursts: r.get::<_, Option<u32>>(8)?.unwrap_or(0),
            },
            basis: "inferred from packet timing",
            experimental: false,
            corroborated_by: None,
            tokens_in: None,
            tokens_out: None,
            model: None,
            cost_usd: None,
            cost_basis: None,
            gpu_energy_j: None,
            energy_basis: "unknown: not stored",
        })
    });
    rows.map_or_else(|_| vec![], |r| r.flatten().collect())
}

/// A task's replay: its steps, GPU readings and its own graph.
///
/// # Errors
/// When the engine is not running, the task is unknown or storage can't be read.
pub fn replay(task_id: &str) -> Result<Replay, String> {
    let snap = super::snapshot().ok_or("AI observability is not running")?;
    let db = super::db_path().ok_or("no data directory")?;
    let store = telemetry::Store::open(&db).map_err(|e| e.to_string())?;
    let recs = store.records(0, Some(task_id), MAX_RECORDS).map_err(|e| e.to_string())?;
    let at = attrib::attribute(&recs);
    let task = report::tasks(&store, &at, 0, Some(task_id))?.into_iter().next().ok_or("unknown task")?;
    let start = task.start_unix_ms;
    let end = task.end_unix_ms.unwrap_or_else(|| jiff::Timestamp::now().as_millisecond());
    let in_task = |t_ms: i64| t_ms >= start - 2_000 && t_ms <= end + 2_000;
    let mut answers: Vec<AnswerRecord> = snap.answers.into_iter().filter(|a| in_task(a.answer.start_us / 1000) && task.program.as_deref() == Some(a.app.as_str())).collect();
    if answers.is_empty()
        && let Some(p) = task.program.as_deref()
    {
        // no longer in memory (the app restarted): the stored answers have the same timing
        answers = stored_answers(&db, Some(p), start - 2_000, end + 2_000);
    }
    let usage: Vec<Usage> = snap
        .usage
        .into_iter()
        .filter(|u| task.program.as_deref() == Some(u.key.app.as_str()) && i64::try_from(u.first_unix).unwrap_or(0) * 1000 <= end && i64::try_from(u.last_unix).unwrap_or(0) * 1000 >= start)
        .collect();
    let hw = hw::snapshot();
    let residency: Vec<hw::Residency> = hw::residency().into_iter().filter(|r| r.first_ns / 1_000_000 <= end && r.last_ns / 1_000_000 >= start).collect();
    let tasks = vec![task.clone()];
    let graph = build(&Inputs { usage: &usage, answers: &answers, at: &at, tasks: &tasks, hw: &hw, residency: &residency, usage_bytes: false }, end / 1000, (end - start) / 1000);
    let steps = steps(&task, &recs, &at, &answers);
    let (gpu, gpu_basis) = gpu_points(start, end, &hw);
    Ok(Replay { task, start_ms: start, end_ms: end, steps, gpu, gpu_basis, graph })
}

#[cfg(test)]
mod tests;
