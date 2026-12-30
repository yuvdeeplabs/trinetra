use crate::countries::flags_pictures::ICONS_SIZE_BIG;
use crate::gui::styles::container::ContainerType;
use crate::gui::styles::style_constants::{FONT_SIZE_FOOTER, TOOLTIP_DELAY};
use crate::gui::styles::types::style_type::StyleType;
use crate::gui::types::message::Message;
use crate::networking::attribution::{
    Attribution, CollectorStatus, Confidence, FlowKey, FlowTable,
};
use crate::networking::manage_packets::get_local_port;
use crate::networking::types::address_port_pair::AddressPortPair;
use crate::networking::types::data_info::DataInfo;
use crate::networking::types::data_representation::DataRepr;
use crate::networking::types::info_address_port_pair::InfoAddressPortPair;
use crate::networking::types::program::Program;
use iced::Element;
use iced::widget::tooltip::Position;
use iced::widget::{Image, Svg, Text, Tooltip, svg};
use listeners::{Process, Protocol};
use picon::IconHandle;

use crate::networking::types::program_icon::ProgramIcon;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

const RETRY_TIMEOUT: u128 = 1500; // milliseconds
const VALID_PROGRAM_TIMEOUT: u128 = 60_000; // milliseconds

pub struct ProgramLookup {
    port_tx: Sender<(u16, Protocol)>,
    program_rx: Receiver<(u16, Protocol, Option<Process>)>,
    icon_key_tx: Sender<String>,
    picon_rx: Receiver<(String, IconHandle, Option<ProgramIcon>)>,
    state: HashMap<(u16, Protocol), LookedUpProgram>,
    programs: HashMap<Program, DataInfo>,
    programs_active_last_interval: HashSet<Program>,
    picons: HashMap<String, IconHandle>,
    /// UI-independent copies of `picons`
    icons: HashMap<String, ProgramIcon>,
    /// Kernel flow observations (confirmed attribution), if a platform collector runs
    flow_table: Option<Arc<FlowTable>>,
    pub collector_status: CollectorStatus,
    /// Processes newly attributed by the collector, drained by the GUI
    new_processes: Vec<Process>,
}

impl ProgramLookup {
    pub fn new(
        port_tx: Sender<(u16, Protocol)>,
        program_rx: Receiver<(u16, Protocol, Option<Process>)>,
        icon_key_tx: Sender<String>,
        picon_rx: Receiver<(String, IconHandle, Option<ProgramIcon>)>,
    ) -> Self {
        #[cfg(not(test))]
        let (flow_table, collector_status) = crate::networking::attribution::collector().clone();
        // unit tests stay deterministic; live tests opt in to the real kernel collector
        #[cfg(test)]
        let (flow_table, collector_status) = if std::env::var_os("TRINETRA_LIVE_COLLECTOR").is_some() {
            crate::networking::attribution::collector().clone()
        } else {
            (None, CollectorStatus::Unavailable("tests".to_string()))
        };
        Self {
            port_tx,
            program_rx,
            icon_key_tx,
            picon_rx,
            state: HashMap::new(),
            programs: HashMap::new(),
            programs_active_last_interval: HashSet::new(),
            picons: HashMap::new(),
            icons: HashMap::new(),
            flow_table,
            collector_status,
            new_processes: Vec::new(),
        }
    }

    /// Attribute a flow: kernel collector match on both endpoints and time (confirmed),
    /// otherwise the existing port-based lookup (inferred). `None` for port-less protocols.
    pub fn attribute(
        &mut self,
        key: &AddressPortPair,
        val: &InfoAddressPortPair,
        is_new_connection: bool,
    ) -> Option<(Program, Attribution)> {
        if let Some(proc) = self.flow_owner(key, val.final_instant) {
            let attribution = Attribution::confirmed(proc.pid);
            let program = self.register_confirmed(proc);
            self.add_data(program.clone(), val.data_info());
            return Some((program, attribution));
        }
        let local_port = get_local_port(key, val.traffic_direction)?;
        let (program, pid) =
            self.lookup_and_add_data(local_port, is_new_connection, val.data_info());
        Some((
            program,
            pid.map_or_else(Attribution::default, Attribution::inferred),
        ))
    }

    fn flow_owner(&self, key: &AddressPortPair, activity: Instant) -> Option<Process> {
        self.flow_table
            .as_ref()?
            .lookup(&FlowKey::from_pair(key)?, activity)
    }

    fn register_confirmed(&mut self, proc: Process) -> Program {
        let program = Program::from_proc(Some(&proc));
        if !self.programs.contains_key(&program) {
            self.request_icon(&program);
            self.new_processes.push(proc);
        }
        program
    }

    fn add_data(&mut self, program: Program, data: DataInfo) {
        self.programs_active_last_interval.insert(program.clone());
        self.programs
            .entry(program)
            .and_modify(|d| d.refresh(data))
            .or_insert(data);
    }

    /// Upgrade recent unconfirmed connections whose kernel events arrived after their packets
    /// (e.g. short-lived connections), moving their data to the confirmed program.
    pub fn reconcile(&mut self, connections: &mut HashMap<AddressPortPair, InfoAddressPortPair>) {
        if self.flow_table.is_none() {
            return;
        }
        let mut moves: Vec<(Program, Program, DataInfo)> = Vec::new();
        for (k, v) in connections.iter_mut() {
            if v.attribution.confidence == Confidence::Confirmed
                || v.program == Program::NotApplicable
                || v.final_instant.elapsed().as_millis() > VALID_PROGRAM_TIMEOUT * 2
            {
                continue;
            }
            if let Some(proc) = self.flow_owner(k, v.final_instant) {
                v.attribution = Attribution::confirmed(proc.pid);
                let program = self.register_confirmed(proc);
                if program != v.program {
                    let old = std::mem::replace(&mut v.program, program.clone());
                    moves.push((old, program, v.data_info()));
                }
            }
        }
        // move only these connections' data: totals also hold connections that have expired,
        // which a recount from the live connections would erase
        for (from, to, data) in moves {
            self.move_data(&from, to, data);
        }
    }

    /// Moves `data` from one owner's session totals to another's.
    fn move_data(&mut self, from: &Program, to: Program, data: DataInfo) {
        if let Some(d) = self.programs.get_mut(from) {
            d.subtract(&data);
            self.programs_active_last_interval.insert(from.clone());
        }
        self.programs_active_last_interval.insert(to.clone());
        self.programs.entry(to).and_modify(|d| d.refresh(data)).or_insert(data);
    }

    pub fn take_new_processes(&mut self) -> Vec<Process> {
        std::mem::take(&mut self.new_processes)
    }

    fn request_icon(&mut self, program: &Program) {
        let icon_key = program.icon_key();
        if !self.picons.contains_key(icon_key) {
            self.picons
                .insert(icon_key.to_string(), DEFAULT_PICON.clone());
            let _ = self.icon_key_tx.send(icon_key.to_string());
        }
    }

    pub fn lookup_and_add_data(
        &mut self,
        key: (u16, Protocol),
        is_new_connection: bool,
        new_data: DataInfo,
    ) -> (Program, Option<u32>) {
        let proc = self.lookup(key, is_new_connection);

        let res = Program::from_proc(proc.as_ref());
        self.add_data(res.clone(), new_data);

        (res, proc.map(|p| p.pid))
    }

    pub fn start_interval(&mut self) {
        for program in self.programs_active_last_interval.drain() {
            if let Some(data) = self.programs.get_mut(&program) {
                data.start_interval();
            }
        }
    }

    pub fn pending_results(&mut self) -> Vec<(u16, Protocol, Option<Process>)> {
        let mut res = Vec::new();
        while let Ok(lookup_res) = self.program_rx.try_recv() {
            res.push(lookup_res);
        }
        res
    }

    fn lookup(&mut self, key: (u16, Protocol), is_new_connection: bool) -> Option<Process> {
        if let Some(looked_up_program) = self.state.get_mut(&key) {
            let program = &looked_up_program.program;
            let was_recently_tried =
                looked_up_program.instant.elapsed().as_millis() < RETRY_TIMEOUT;
            let program_still_valid =
                looked_up_program.instant.elapsed().as_millis() < VALID_PROGRAM_TIMEOUT;
            let already_retried = looked_up_program.retried;

            if program.is_some() && is_new_connection && !program_still_valid {
                looked_up_program.retried = false;
                looked_up_program.instant = Instant::now();
                // send this to the listeners routine
                let _ = self.port_tx.send(key);
                return None;
            }

            if program.is_none() && is_new_connection && !was_recently_tried {
                looked_up_program.retried = program_still_valid;
                looked_up_program.instant = Instant::now();
                // send this to the listeners routine
                let _ = self.port_tx.send(key);
                return None;
            }

            if program.is_none() && !is_new_connection && !was_recently_tried && !already_retried {
                looked_up_program.retried = true;
                looked_up_program.instant = Instant::now();
                // send this to the listeners routine
                let _ = self.port_tx.send(key);
                return None;
            }

            program.clone()
        } else {
            let looked_up_program = LookedUpProgram {
                program: None,
                instant: Instant::now(),
                retried: false,
            };
            self.state.insert(key, looked_up_program);
            // send this to the listeners routine
            let _ = self.port_tx.send(key);
            None
        }
    }

    pub fn update(
        &mut self,
        lookup_res: (u16, Protocol, Option<Process>),
        connections: &mut HashMap<AddressPortPair, InfoAddressPortPair>,
    ) {
        let key = (lookup_res.0, lookup_res.1);
        let proc = lookup_res.2;

        let program = Program::from_proc(proc.as_ref());

        // icon retrieval
        self.request_icon(&program);
        let pid = proc.as_ref().map(|p| p.pid);

        // associate unassigned recent connections on port with the program
        if proc.is_some() {
            let mut reassigned_data = DataInfo::default();
            for (k, v) in connections.iter_mut() {
                if !v.program.is_unknown() {
                    continue;
                }

                if v.final_instant.elapsed().as_millis() < VALID_PROGRAM_TIMEOUT
                    && get_local_port(k, v.traffic_direction) == Some(key)
                {
                    v.program = program.clone();
                    v.attribution = pid.map_or_else(Attribution::default, Attribution::inferred);
                    reassigned_data.refresh(v.data_info());
                }
            }

            if reassigned_data.tot_data(DataRepr::packets(false)) > 0 {
                // from Unknown to the program; Unknown keeps what its expired connections carried
                self.move_data(&Program::Unknown, program, reassigned_data);
            }
        }

        // or_insert not needed: key is always inserted in lookup() before being sent to the thread
        self.state.entry(key).and_modify(|looked_up_program| {
            looked_up_program.program = proc;
            looked_up_program.instant = Instant::now();
        });
    }

    pub fn handle_pending_icons(&mut self) {
        while let Ok((icon_key, picon, icon)) = self.picon_rx.try_recv() {
            if let Some(icon) = icon {
                self.icons.insert(icon_key.clone(), icon);
            }
            self.picons.insert(icon_key, picon);
        }
    }

    /// Executable icon for `icon_key`, once retrieved.
    pub fn icon(&self, icon_key: &str) -> Option<&ProgramIcon> {
        self.icons.get(icon_key)
    }

    pub fn programs(&self) -> &HashMap<Program, DataInfo> {
        &self.programs
    }

    pub fn picon_tooltip<'a>(
        &self,
        icon_key: &str,
        program_path: String,
        opacity: f32,
    ) -> Tooltip<'a, Message, StyleType> {
        let tooltip_class = if program_path.is_empty() {
            ContainerType::Standard
        } else {
            ContainerType::Tooltip
        };

        let handle = self.picons.get(icon_key).unwrap_or(&DEFAULT_PICON);
        let content: Element<Message, StyleType> = match handle {
            IconHandle::Image(image_handle) => Image::new(image_handle)
                .opacity(opacity)
                .width(ICONS_SIZE_BIG)
                .height(ICONS_SIZE_BIG)
                .into(),
            IconHandle::Svg(svg_handle) => Svg::new(svg_handle.clone())
                .opacity(opacity)
                .width(ICONS_SIZE_BIG)
                .height(ICONS_SIZE_BIG)
                .into(),
        };

        Tooltip::new(
            content,
            Text::new(program_path).size(FONT_SIZE_FOOTER),
            Position::FollowCursor,
        )
        .snap_within_viewport(true)
        .class(tooltip_class)
        .delay(TOOLTIP_DELAY)
    }
}

struct LookedUpProgram {
    program: Option<Process>,
    instant: Instant,
    retried: bool,
}

pub fn lookup_program(
    port_rx: &Receiver<(u16, Protocol)>,
    program_tx: &Sender<(u16, Protocol, Option<Process>)>,
) {
    #[cfg(feature = "ai")]
    let mut idle = None;
    while let Ok((port, protocol)) = port_rx.recv() {
        #[cfg(feature = "ai")]
        let program = owner_of(port, protocol, &mut idle);
        #[cfg(not(feature = "ai"))]
        let program = listeners::get_process_by_port(port, protocol).ok();
        let _ = program_tx.send((port, protocol, program));
    }
}

/// [`listeners::get_process_by_port`] without its slow part: for a process that can't be opened
/// (Windows services mostly) it goes through a snapshot of all processes, 10 ms or more each time.
/// Owner and name are read anew for every port. Only the idle process is remembered (`idle`): it
/// owns closing connections, is always pid 0 and that pid is never given to another process.
#[cfg(feature = "ai")]
fn owner_of(port: u16, protocol: Protocol, idle: &mut Option<Process>) -> Option<Process> {
    use trinetra_procinfo::{port_owner, protected_name};
    match port_owner(port, matches!(protocol, Protocol::UDP)) {
        Ok(Some(0)) if idle.is_some() => return idle.clone(),
        Ok(Some(pid)) if pid != 0 => {
            // `listeners` reads names in the system's code page: only plain ones are sure to match
            if let Some(name) = protected_name(pid).filter(|n| n.is_ascii()) {
                return Some(Process { pid, name, path: String::new() });
            }
        }
        // read, and nothing has the port: `listeners` would read the same tables again
        Ok(None) => return None,
        // not readable or not supported here: `listeners` decides
        _ => {}
    }
    let found = listeners::get_process_by_port(port, protocol).ok()?;
    if found.pid == 0 {
        *idle = Some(found.clone());
    }
    Some(found)
}

pub fn get_picon(
    icon_key_rx: &Receiver<String>,
    picon_tx: &Sender<(String, IconHandle, Option<ProgramIcon>)>,
    favorite_programs: Vec<Program>,
) {
    let mut unique_icon_keys = HashSet::new();

    let mut get_and_send_picon = |icon_key: String| {
        if !icon_key.is_empty()
            && unique_icon_keys.insert(icon_key.clone())
            && let Some(handle) = picon::get_icon(&icon_key)
        {
            let icon = ProgramIcon::from_picon(&handle);
            let _ = picon_tx.send((icon_key, handle, icon));
        }
    };

    // first get picons for saved favorite programs
    for program in favorite_programs {
        let icon_key = program.icon_key().to_string();
        get_and_send_picon(icon_key);
    }

    while let Ok(icon_key) = icon_key_rx.recv() {
        get_and_send_picon(icon_key);
    }
}

const DEFAULT_PICON_BYTES: &[u8] =
    include_bytes!("../../../resources/embedded_icons/default_picon.svg");

static DEFAULT_PICON: std::sync::LazyLock<IconHandle> =
    std::sync::LazyLock::new(|| IconHandle::Svg(svg::Handle::from_memory(DEFAULT_PICON_BYTES)));

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod stabilization_tests {
    use super::*;
    use crate::networking::types::traffic_direction::TrafficDirection;

    fn lookup() -> ProgramLookup {
        let (port_tx, _) = std::sync::mpsc::channel();
        let (_, program_rx) = std::sync::mpsc::channel();
        let (icon_key_tx, _) = std::sync::mpsc::channel();
        let (_, picon_rx) = std::sync::mpsc::channel();
        ProgramLookup::new(port_tx, program_rx, icon_key_tx, picon_rx)
    }

    fn bytes(n: u128) -> DataInfo {
        let mut d = DataInfo::default();
        d.add_packets(1, n, TrafficDirection::Incoming, Instant::now());
        d
    }

    #[test]
    fn moving_a_connection_keeps_what_expired_connections_carried() {
        let mut pl = lookup();
        // unattributed: 1000 B from connections that have expired, 100 B from a live one
        pl.programs.insert(Program::Unknown, bytes(1_100));
        let app = Program::NamePath(("app".into(), "/bin/app".into()));
        pl.programs.insert(app.clone(), bytes(5_000));
        pl.move_data(&Program::Unknown, app.clone(), bytes(100));
        let total = |p: &Program| pl.programs()[p].tot_data(DataRepr::bytes(false));
        assert_eq!(total(&Program::Unknown), 1_000);
        assert_eq!(total(&app), 5_100);
    }
}

#[cfg(all(test, feature = "ai"))]
#[allow(clippy::unwrap_used, clippy::print_stdout)]
mod owner_tests {
    use super::*;

    /// Every port in use on this computer: the same answer as `listeners`, and nothing remembered
    /// but the idle process.
    #[test]
    fn live_same_owner_as_listeners() {
        let mut idle = None;
        let ports: HashSet<(u16, bool)> =
            listeners::get_all().unwrap().iter().map(|l| (l.socket.port(), matches!(l.protocol, Protocol::UDP))).chain([(1, false), (1, true)]).collect();
        let (mut same, mut moved, mut protected, mut closing, mut times) = (0, 0, 0, 0, (0.0, 0.0));
        for _ in 0..3 {
            for (port, udp) in &ports {
                let p = || if *udp { Protocol::UDP } else { Protocol::TCP };
                let direct = || listeners::get_process_by_port(*port, p()).ok();
                let t = Instant::now();
                let before = direct();
                times.0 += t.elapsed().as_secs_f64() * 1e3;
                let t = Instant::now();
                let ours = owner_of(*port, p(), &mut idle);
                times.1 += t.elapsed().as_secs_f64() * 1e3;
                assert!(idle.as_ref().is_none_or(|i| i.pid == 0));
                if ours == before {
                    same += 1;
                    protected += usize::from(ours.as_ref().is_some_and(|x| x.path.is_empty() && x.pid != 0));
                    closing += usize::from(ours.is_some_and(|x| x.pid == 0));
                } else {
                    // the port changed hands in between, which the direct answer then shows too
                    assert_eq!(ours, direct(), "port {port} udp {udp}");
                    moved += 1;
                }
            }
        }
        println!("{same} same ({protected} protected, {closing} closing), {moved} changed meanwhile; listeners {:.0} ms, ours {:.0} ms", times.0, times.1);
    }
}
