import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Phase =
    | { phase: "idle" | "checking" | "upToDate" }
    | { phase: "available"; version: string; notes: string | null }
    | { phase: "downloading"; version: string; received: number; total: number | null }
    | { phase: "ready" | "installing"; version: string };
type Status = Phase & {
    current: string;
    source: string | null;
    channel: string | null;
    autoCheck: boolean | null;
    unavailable: string | null;
    error: string | null;
};

const mb = (n: number) => `${(n / 1e6).toFixed(1)} MB`;

/** First-launch question. Off unless ticked, and not shown by builds that can't update themselves. */
export function UpdateConsent({ onChange }: { onChange: (on: boolean) => void }) {
    const [status, setStatus] = useState<Status | null>(null);
    const [on, setOn] = useState(false);
    useEffect(() => {
        invoke<Status>("update_status").then((s) => {
            if (s.unavailable) return;
            setStatus(s);
            // the guide can be opened again later: show the choice already made
            setOn(s.autoCheck === true);
            onChange(s.autoCheck === true);
        }, () => {});
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);
    if (!status) return null;
    return (
        <label className="update-auto">
            <input
                type="checkbox"
                checked={on}
                onChange={(e) => {
                    setOn(e.target.checked);
                    onChange(e.target.checked);
                }}
            />
            <span>
                Check for updates once a day
                <span className="subtle">
                    Asks {status.source} for the newest version number, which shows it your address. Nothing about this computer is sent, and
                    nothing is downloaded or installed without you. You can change this in About.
                </span>
            </span>
        </label>
    );
}

/** Saves the first-launch answer; builds without the updater have nothing to save. */
export const saveUpdateConsent = (enabled: boolean) => invoke("update_set_auto", { enabled }).catch(() => {});

/** Says that a daily check found a new version. Absent unless the user agreed to that check. */
export function UpdateNotice({ onOpen }: { onOpen: () => void }) {
    const [version, setVersion] = useState<string | null>(null);
    const [hidden, setHidden] = useState<string | null>(null);
    useEffect(() => {
        const look = () =>
            invoke<Status>("update_status").then(
                (s) => setVersion(s.autoCheck && s.phase === "available" ? s.version : null),
                () => clearInterval(t),
            );
        const t = setInterval(look, 60_000);
        void look();
        return () => clearInterval(t);
    }, []);
    if (!version || version === hidden) return null;
    return (
        <div className="update-notice" role="status">
            <button type="button" className="link" onClick={() => (setHidden(version), onOpen())}>
                Trinetra {version} is available
            </button>
            <button type="button" className="link" aria-label="Dismiss" onClick={() => setHidden(version)}>
                ✕
            </button>
        </div>
    );
}

/** In-app updates. Each step runs only when its button is pressed; the backend keeps the state,
 *  so leaving the page doesn't stop a download. Absent from builds without the updater. */
export default function Updates() {
    const [status, setStatus] = useState<Status | null>(null);
    const [failed, setFailed] = useState<string | null>(null);
    const refresh = useCallback(() => invoke<Status>("update_status").then(setStatus), []);
    useEffect(() => {
        refresh().catch(() => setStatus(null));
    }, [refresh]);

    const busy = status?.phase === "checking" || status?.phase === "downloading" || status?.phase === "installing";
    useEffect(() => {
        if (!busy) return;
        const t = setInterval(() => refresh().catch(() => {}), 500);
        return () => clearInterval(t);
    }, [busy, refresh]);

    if (!status) return null;
    const run = (command: string) => {
        setFailed(null);
        // the command answers when the step is over; the first refresh shows it started
        invoke<Status>(command).then(setStatus, (e) => setFailed(String(e)));
        setTimeout(() => refresh().catch(() => {}), 50);
    };
    const button = (label: string, command: string) => (
        <button type="button" className="action" onClick={() => run(command)}>
            {label}
        </button>
    );
    const error = failed ?? status.error;

    return (
        <section className="about-section" aria-labelledby="updates-title">
            <h2 id="updates-title" className="list-title">
                Updates
            </h2>
            <div className="update-card">
            {status.unavailable ? (
                <p className="subtle">{status.unavailable}</p>
            ) : (
                <>
                    <p className="subtle">
                        Checking and downloading contact {status.source}, which sees your address, as with any download. An update
                        is installed only if it carries the project’s signature.
                        {status.channel === "preview" && " This is a preview version: it follows preview releases."}
                    </p>
                    <label className="update-auto">
                        <input
                            type="checkbox"
                            checked={status.autoCheck === true}
                            onChange={(e) =>
                                invoke<Status>("update_set_auto", { enabled: e.target.checked }).then(setStatus, (x) => setFailed(String(x)))
                            }
                        />
                        <span>
                            Check once a day
                            <span className="subtle">Only checks. Downloading and installing always wait for you.</span>
                        </span>
                    </label>
                    <p role="status">
                        {status.phase === "checking" && "Checking…"}
                        {status.phase === "upToDate" && `Version ${status.current} is the newest.`}
                        {status.phase === "available" && `Version ${status.version} is available.`}
                        {status.phase === "downloading" && `Downloading version ${status.version}…`}
                        {status.phase === "ready" && `Version ${status.version} is downloaded and its signature is genuine.`}
                        {status.phase === "installing" && `Installing version ${status.version}. Trinetra closes and opens again.`}
                    </p>
                    {status.phase === "available" && status.notes && <p className="subtle update-notes">{status.notes}</p>}
                    {status.phase === "downloading" && (
                        <div className="update-progress">
                            <progress aria-label="Download" max={status.total ?? undefined} value={status.total ? status.received : undefined} />
                            <span className="subtle">
                                {mb(status.received)}
                                {status.total ? ` of ${mb(status.total)}` : ""}
                            </span>
                        </div>
                    )}
                    {error && <p role="alert">Not done: {error}.</p>}
                    {(status.phase === "idle" || status.phase === "upToDate") && button("Check for updates", "update_check")}
                    {status.phase === "available" && button("Download", "update_download")}
                    {status.phase === "downloading" && (
                        <button type="button" className="action" onClick={() => void invoke("update_cancel").catch(() => {})}>
                            Cancel
                        </button>
                    )}
                    {status.phase === "ready" && (
                        <>
                            <p className="subtle">Monitoring stops for the moment it takes to install, and a packet recording is ended and saved. History and settings are kept.</p>
                            {button("Install and restart", "update_install")}
                            {error && button("Check again", "update_check")}
                        </>
                    )}
                </>
            )}
            </div>
        </section>
    );
}
