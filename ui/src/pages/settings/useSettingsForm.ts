// What the settings pages of both apps do alike: load the settings into a form, keep it up to date
// with what the app changes itself, save it or take it back.

import { useEffect, useRef, useState } from "react";
import { api, SERVICES, type Problem, type Settings, type Status } from "../../api";
import { asProblem } from "../../i18n";
import { formatAddress, parseAddress } from "./address";
import { addressValid as knowledgeAddressValid } from "./KnowledgeSection";

export function useSettingsForm(status: Status, onStatus: (status: Status) => void) {
  const [saved, setSaved] = useState<Settings | null>(null);
  const [form, setForm] = useState<Settings | null>(null);
  const [loadError, setLoadError] = useState<Problem | null>(null);
  const [saveError, setSaveError] = useState<Problem | null>(null);
  const [done, setDone] = useState(false);
  const [saving, setSaving] = useState(false);
  // The address is being checked, or the app cannot listen there (ServerSection).
  const [addressBlocked, setAddressBlocked] = useState(false);

  useEffect(() => {
    api
      .getSettings()
      .then((settings) => {
        setSaved(settings);
        setForm(settings);
      })
      .catch((e) => setLoadError(asProblem(e)));
  }, []);

  useEffect(() => {
    if (!done) return;
    const timer = setTimeout(() => setDone(false), 4000);
    return () => clearTimeout(timer);
  }, [done]);

  // The default model and effort, like the switches, are set on the status page (the model in
  // the tray too): what the form holds of them is never saved (the app keeps its own).
  //
  // A connect or the MCP switch changed [knowledge]: the form takes the new values, except in
  // what the user is typing (a service's address or token).
  const savedRef = useRef(saved);
  savedRef.current = saved;
  const asked = useRef(0);
  useEffect(() => {
    if (!savedRef.current) return;
    const request = ++asked.current;
    api
      .getSettings()
      .then((fresh) => {
        if (request !== asked.current) return; // a later change has asked again
        const before = savedRef.current?.knowledge;
        setForm((current) => {
          if (!current || !before) return current;
          const typed = (a: unknown, b: unknown) => JSON.stringify(a) !== JSON.stringify(b);
          const knowledge = { ...fresh.knowledge };
          for (const s of SERVICES) if (typed(current.knowledge[s], before[s])) knowledge[s] = current.knowledge[s];
          // SharePoint's address being typed stays; whether it is connected is the app's to say.
          if (typed(current.knowledge.sharepoint.url, before.sharepoint.url)) knowledge.sharepoint = { ...knowledge.sharepoint, url: current.knowledge.sharepoint.url };
          // A "Disconnect" that waits to be saved stays too (the app can only connect it).
          if (before.sharepoint.connected && !current.knowledge.sharepoint.connected) knowledge.sharepoint = { ...knowledge.sharepoint, connected: false };
          return { ...current, knowledge };
        });
        setSaved((current) => current && { ...current, knowledge: fresh.knowledge });
      })
      .catch(() => {});
  }, [status.knowledge.revision]);

  // Shallow-copies the section being changed; the rest is shared with the previous value.
  function update<K extends keyof Settings>(section: K, change: Partial<Settings[K]>) {
    setDone(false);
    setForm((current) => (current ? { ...current, [section]: { ...current[section], ...change } } : current));
  }

  const dirty = JSON.stringify(form) !== JSON.stringify(saved);
  // ServerSection sets port 0 while its address field holds no valid address; a hand-edited
  // config.toml can hold one too (a system port).
  const addressValid = !!form && "host" in parseAddress(formatAddress(form.server.host, form.server.port)) && !addressBlocked;
  const valid = addressValid && [...SERVICES, "sharepoint" as const].every((s) => knowledgeAddressValid(form.knowledge[s].url));

  async function save() {
    if (!form) return;
    setSaving(true);
    setSaveError(null);
    try {
      onStatus(await api.saveSettings(form));
      setSaved(form);
      setDone(true);
    } catch (e) {
      setSaveError(asProblem(e));
    } finally {
      setSaving(false);
    }
  }

  function revert() {
    setForm(saved);
    setSaveError(null);
  }

  /// A value the app has saved already: both the form and the saved settings take it.
  function take(change: (settings: Settings) => Settings) {
    setSaved((current) => current && change(current));
    setForm((current) => current && change(current));
  }

  return { form, saved, loadError, update, take, setAddressBlocked, bar: { dirty, valid, saving, done, saveError, onSave: save, onRevert: revert } };
}
