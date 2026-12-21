import { useEffect, useRef, useState } from "react";
import { Alert, Button, Group, Loader, Stack } from "@mantine/core";
import { api, SERVICES, type Problem, type Settings, type Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { asProblem, useI18n } from "../../i18n";
import { formatAddress, parseAddress } from "./address";
import { AdvancedSettings } from "./AdvancedSettings";
import { addressValid as knowledgeAddressValid } from "./KnowledgeSection";
import { KnowledgeTile } from "./KnowledgeTile";
import { capacityValid } from "./CapacitySection";
import { ClientsTile } from "./ClientsTile";
import { GeneralTile } from "./GeneralTile";
import { SaveBar } from "./SaveBar";
import { UpdateTile } from "./UpdateTile";

type Props = { status: Status; onStatus: (status: Status) => void };

export function SettingsPage({ status, onStatus }: Props) {
  const { t, words } = useI18n();
  const [saved, setSaved] = useState<Settings | null>(null);
  const [form, setForm] = useState<Settings | null>(null);
  const [loadError, setLoadError] = useState<Problem | null>(null);
  const [saveError, setSaveError] = useState<Problem | null>(null);
  // What a button of this page could not do (open a folder, an update, the trace log): not the
  // save bar's concern.
  const [actionError, setActionError] = useState<Problem | null>(null);
  const [done, setDone] = useState(false);
  const [saving, setSaving] = useState(false);
  // The proxy address is being checked, or the app cannot listen there (ServerSection).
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

  if (loadError) return <Alert color="red">{t("settings.load_error", { error: words(loadError) })}</Alert>;
  if (!form || !saved) return <Loader size="sm" />;

  // Shallow-copies the section being changed; the rest is shared with the previous value.
  function update<K extends keyof Settings>(section: K, change: Partial<Settings[K]>) {
    setDone(false);
    setForm((current) => (current ? { ...current, [section]: { ...current[section], ...change } } : current));
  }

  const dirty = JSON.stringify(form) !== JSON.stringify(saved);
  // ServerSection sets port 0 while its address field holds no valid address; a hand-edited
  // config.toml can hold one too (a system port).
  const addressValid = "host" in parseAddress(formatAddress(form.server.host, form.server.port)) && !addressBlocked;
  const capacitiesValid = Object.values(form.models.capacity).every(capacityValid);
  const urlsValid = [...SERVICES, "sharepoint" as const].every((s) => knowledgeAddressValid(form.knowledge[s].url));
  const valid = addressValid && form.tachyon.tool_namespaces.length > 0 && capacitiesValid && urlsValid;

  // A measurement already saved its value: both the form and the saved settings take it.
  function capacityMeasured(model: string, bytes: number) {
    const take = (settings: Settings | null) =>
      settings && { ...settings, models: { ...settings.models, capacity: { ...settings.models.capacity, [model]: bytes } } };
    setSaved(take);
    setForm(take);
  }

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

  return (
    <Stack gap="md" flex={1}>
      <Reveal show={!!actionError} gap="md">
        <Alert color="red" withCloseButton onClose={() => setActionError(null)}>
          {words(actionError)}
        </Alert>
      </Reveal>

      <GeneralTile form={form} update={update} />

      <UpdateTile status={status} onError={setActionError} />

      <ClientsTile status={status} onStatus={onStatus} />

      <KnowledgeTile form={form} status={status} update={update} />

      <AdvancedSettings
        form={form}
        update={update}
        savedCapacity={saved.models.capacity}
        onCapacityMeasured={capacityMeasured}
        savedServer={saved.server}
        url={status.url}
        onAddressBlocked={setAddressBlocked}
        status={status}
        onStatus={onStatus}
        onError={setActionError}
      />

      <Group>
        <Button variant="default" onClick={() => api.openFolder("logs").catch((e) => setActionError(asProblem(e)))}>
          {t("settings.open_logs")}
        </Button>
        <Button variant="default" onClick={() => api.openFolder("data").catch((e) => setActionError(asProblem(e)))}>
          {t("settings.open_data")}
        </Button>
      </Group>

      <SaveBar
        dirty={dirty}
        valid={valid}
        saving={saving}
        done={done}
        saveError={saveError}
        onSave={save}
        onRevert={() => {
          setForm(saved);
          setSaveError(null);
        }}
      />
    </Stack>
  );
}
