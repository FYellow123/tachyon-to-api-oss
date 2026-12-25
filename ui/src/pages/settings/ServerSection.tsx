import { useEffect, useRef, useState } from "react";
import { PasswordInput, Stack, Text, TextInput } from "@mantine/core";
import { api, type AddressCheck, type Settings } from "../../api";
import { asProblem, useI18n } from "../../i18n";
import { Smooth } from "../../components/Smooth";
import { formatAddress, isLoopback, parseAddress } from "./address";
import { Section } from "./Section";
import type { SectionProps } from "./form";

type Props = SectionProps & {
  saved: Settings["server"]; // as saved: an address equal to it needs no check
  url: string | null; // where the proxy listens now (Status.url)
  onBlocked: (blocked: boolean) => void; // the address may not be saved (being checked, or no good)
};

/// How long typing pauses before a new address is checked.
const CHECK_AFTER_MS = 400;

/// Where the proxy listens ("http://host:port", 2026-11-06: host and port in one field, checked
/// before it is saved), and its API key.
export function ServerSection({ form, update, saved, url, onBlocked }: Props) {
  const { t, words } = useI18n();
  const { server } = form;
  const [text, setText] = useState(() => formatAddress(server.host, server.port));
  const [check, setCheck] = useState<{ key: string; result: AddressCheck | null } | null>(null);
  const parsed = parseAddress(text);
  const valid = "host" in parsed;
  // A new, well-formed address: checked by the app.
  const key = valid && (parsed.host !== saved.host || parsed.port !== saved.port) ? `${parsed.host}:${parsed.port}` : "";
  const latest = useRef(key); // an answer for an address no longer in the field is dropped
  latest.current = key;

  // The form changed from outside (reverted, reloaded): show it. Port 0 is this field's own "not a
  // valid address" (it keeps the save button off), so the text being typed stays.
  useEffect(() => {
    if (server.port === 0) return;
    if (!valid || parsed.host !== server.host || parsed.port !== server.port) setText(formatAddress(server.host, server.port));
  }, [server.host, server.port]); // only when the form changes

  useEffect(() => {
    if (!key || !valid) {
      setCheck(null);
      onBlocked(false);
      return;
    }
    setCheck({ key, result: null });
    onBlocked(true); // until the answer comes
    const { host, port } = parsed;
    const timer = setTimeout(() => {
      const answer = (result: AddressCheck) => {
        if (latest.current !== key) return;
        setCheck({ key, result });
        onBlocked(result.state === "not_here" || result.state === "failed");
      };
      api.checkAddress(host, port).then(answer, (e) => answer({ state: "failed", error: asProblem(e) }));
    }, CHECK_AFTER_MS);
    return () => clearTimeout(timer);
  }, [key]);

  function change(next: string) {
    setText(next);
    const address = parseAddress(next);
    update("server", "host" in address ? { host: address.host, port: address.port } : { port: 0 });
  }

  // Under the field: what the check found, a warning for an address other computers can reach,
  // and where the proxy really listens when that is another port.
  const notes: { text: string; color?: string }[] = [];
  const result = check?.result;
  if (valid && check) {
    const args = { port: parsed.port, host: parsed.host, error: result && "error" in result ? words(result.error) : "" };
    if (!result) notes.push({ text: t("settings.address.checking") });
    else if (result.state === "free") notes.push({ text: t("settings.address.free"), color: "var(--tta-ok)" });
    else if (result.state === "taken") notes.push({ text: t("settings.address.taken", args), color: "var(--tta-warn)" });
    else if (result.state === "other_proxy") notes.push({ text: t("settings.address.other_proxy", args), color: "var(--tta-warn)" });
    else if (result.state === "not_here") notes.push({ text: t("settings.address.not_here", args), color: "var(--tta-err)" });
    else notes.push({ text: t("settings.address.failed", args), color: "var(--tta-err)" });
  }
  if (valid && !isLoopback(parsed.host)) {
    const advice = server.api_key ? "" : ` ${t("settings.address.remote.key")}`;
    notes.push({ text: `${t("settings.address.remote")}${advice}`, color: "var(--tta-warn)" });
  }
  const listening = url ? new URL(url).port : "";
  if (url && listening !== String(saved.port)) notes.push({ text: t("settings.address.actual", { url }) });

  return (
    <Section title={t("settings.section.server")}>
      {/* The notes, and the field's own error, come and go while typing. */}
      <Smooth>
        <Stack gap={6}>
          <TextInput
            label={t("settings.address")}
            description={t("settings.address.hint")}
            value={text}
            onChange={(event) => change(event.currentTarget.value)}
            onBlur={() => valid && setText(formatAddress(parsed.host, parsed.port))}
            error={valid ? undefined : t(parsed.error)}
            spellCheck={false}
            inputContainer={(input) => <div style={{ maxWidth: 320 }}>{input}</div>}
          />
          {notes.map((note) => (
            <Text key={note.text} size="xs" c={note.color ?? "dimmed"} style={{ wordBreak: "break-word" }}>
              {note.text}
            </Text>
          ))}
        </Stack>
      </Smooth>
      <PasswordInput
        label={t("settings.api_key")}
        description={t("settings.api_key.hint")}
        value={server.api_key}
        onChange={(event) => update("server", { api_key: event.currentTarget.value })}
      />
    </Section>
  );
}
