import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, Anchor, Center, Checkbox, Drawer, Loader, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import { api, type Problem, type Status, type TeamsChat, type TeamsChoice, type TeamsList } from "../../api";
import { Reveal } from "../../components/Reveal";
import { integer, locale } from "../../format";
import { asProblem, useI18n, type MessageKey } from "../../i18n";

/// The kinds, the most personal first: those are the ones to leave out.
const KINDS: { kind: TeamsChat["kind"]; name: MessageKey }[] = [
  { kind: "one_to_one", name: "teams.kind.one_to_one" },
  { kind: "group", name: "teams.kind.group" },
  { kind: "meeting", name: "teams.kind.meeting" },
  { kind: "channel", name: "teams.kind.channel" },
];
const FIRST = 8; // chats of a group shown at first: the ones used last

const levelOf = (kind: TeamsChat["kind"]) => `kind:${kind}`;
const above = (chat: TeamsChat) => (chat.team ? [chat.team.id, levelOf(chat.kind)] : [levelOf(chat.kind)]);

type Props = {
  opened: boolean;
  onClose: () => void;
  onStatus: (status: Status) => void;
};

/// Which Teams chats are searched, from the whole to the single one: the four kinds, the teams of
/// the channels, the chats. All are closed at first. Everything is searched but what is unchecked;
/// a group's own box counts for the chats that come later, too. Each click counts at once.
export function TeamsChats({ opened, onClose, onStatus }: Props) {
  const { t } = useI18n();
  return (
    <Drawer
      opened={opened}
      onClose={onClose}
      position="right"
      size="lg"
      title={
        <span className="tta-display" style={{ fontWeight: 750, fontSize: 18 }}>
          {t("teams.title")}
        </span>
      }
    >
      <Chats onStatus={onStatus} />
    </Drawer>
  );
}

function Chats({ onStatus }: { onStatus: (status: Status) => void }) {
  const { t, words } = useI18n();
  const [list, setList] = useState<TeamsList | null>(null);
  const [error, setError] = useState<Problem | null>(null);
  const [filter, setFilter] = useState("");
  const [saving, setSaving] = useState(false);

  // At once as the app read them last, then as they are now.
  useEffect(() => {
    let gone = false;
    const load = async (fresh: boolean) => {
      const next = await api.knowledgeTeamsChats(fresh);
      if (!gone) setList(next);
    };
    load(false)
      .then(() => load(true))
      .catch((e) => !gone && setError(asProblem(e)));
    return () => {
      gone = true;
    };
  }, []);

  const wanted = useMemo(() => filter.normalize("NFKC").toLowerCase().split(/\s+/).filter(Boolean), [filter]);
  const matches = useMemo(() => {
    if (!list || wanted.length === 0) return null;
    return list.chats.filter((chat) => {
      const name = chat.name.normalize("NFKC").toLowerCase();
      return wanted.every((word) => name.includes(word));
    });
  }, [list, wanted]);

  const choose = useCallback(
    async (choice: TeamsChoice, excluded: boolean) => {
      setSaving(true);
      setError(null);
      try {
        onStatus(await api.chooseKnowledgeTeams([choice], excluded));
        setList(await api.knowledgeTeamsChats(false));
      } catch (e) {
        setError(asProblem(e));
      } finally {
        setSaving(false);
      }
    },
    [onStatus],
  );

  const out = useMemo(() => new Set(list?.excluded), [list]);
  const chatRow = (chat: TeamsChat, whole = false) => <ChatRow key={chat.id} chat={chat} whole={whole} out={out.has(chat.id)} disabled={saving} onChoose={choose} />;
  const group = { out, saving, onChoose: choose, chatRow };
  return (
    <Stack gap="sm">
      <Text size="xs" c="dimmed">
        {t("teams.hint")}
      </Text>
      {error && <Alert color="red">{words(error)}</Alert>}
      {list === null && !error && (
        <Center py="xl">
          <Loader size="sm" />
        </Center>
      )}
      {list !== null && (
        <>
          <TextInput placeholder={t("teams.filter")} aria-label={t("teams.filter")} value={filter} onChange={(event) => setFilter(event.currentTarget.value)} />
          {matches === null ? (
            <Stack gap={2}>
              {KINDS.map(({ kind, name }) => {
                const chats = list.chats.filter((chat) => chat.kind === kind);
                if (chats.length === 0) return null;
                return (
                  <Group key={kind} level={levelOf(kind)} above={[]} name={t(name)} chats={chats} {...group}>
                    {kind === "channel" ? <Teams chats={chats} {...group} /> : <Rows chats={chats} chatRow={chatRow} />}
                  </Group>
                );
              })}
            </Stack>
          ) : matches.length > 0 ? (
            <Rows chats={matches} chatRow={(chat) => chatRow(chat, true)} />
          ) : (
            <Text size="sm" c="dimmed">
              {t("teams.no_match")}
            </Text>
          )}
        </>
      )}
    </Stack>
  );
}

type GroupProps = {
  out: ReadonlySet<string>; // the levels that are left out
  saving: boolean;
  onChoose: (choice: TeamsChoice, excluded: boolean) => void;
  chatRow: (chat: TeamsChat) => ReactNode;
};

/// A kind or a team: its box, its name, and how many chats are in it; a click on the name opens it.
function Group({
  level,
  above: over,
  name,
  chats,
  out,
  saving,
  onChoose,
  children,
}: GroupProps & { level: string; above: string[]; name: string; chats: TeamsChat[]; children: ReactNode }) {
  const { lang, t } = useI18n();
  const [open, setOpen] = useState(false);
  const excluded = chats.filter((chat) => out.has(chat.id)).length;
  const off = out.has(level);
  // Neither all in nor all out, its own word for later chats included.
  const mixed = excluded !== (off ? chats.length : 0);
  const below = [...new Set(chats.flatMap((chat) => [chat.id, ...above(chat)]))].filter((l) => l !== level && !over.includes(l));
  const count = integer(lang, chats.length);
  return (
    <div>
      <div className="tta-teams-row">
        <Checkbox
          size="sm"
          aria-label={name}
          checked={!off && !mixed}
          indeterminate={mixed}
          disabled={saving}
          onChange={() => onChoose({ level, above: over, below }, !off && !mixed)}
        />
        <UnstyledButton className="tta-teams-open" aria-expanded={open} onClick={() => setOpen(!open)}>
          <span className="tta-teams-name" style={{ fontWeight: 600 }}>
            {name}
          </span>
          <span className="tta-teams-note">{excluded > 0 ? t("teams.group.some", { count, excluded: integer(lang, excluded) }) : count}</span>
          <span className="tta-teams-arrow" data-open={open || undefined} aria-hidden="true" />
        </UnstyledButton>
      </div>
      <Reveal show={open}>
        <div className="tta-teams-below">{open && children}</div>
      </Reveal>
    </div>
  );
}

/// The channels, by their teams (the one used last first); one without a team stands by itself.
function Teams({ chats, ...group }: GroupProps & { chats: TeamsChat[] }) {
  const teams = new Map<string, TeamsChat[]>();
  for (const chat of chats) {
    const key = chat.team?.id ?? chat.id;
    teams.set(key, [...(teams.get(key) ?? []), chat]);
  }
  return (
    <Stack gap={2}>
      {[...teams].map(([key, channels]) => {
        const team = channels[0].team;
        if (!team) return group.chatRow(channels[0]);
        return (
          <Group key={key} level={team.id} above={["kind:channel"]} name={team.name} chats={channels} {...group}>
            <Rows chats={channels} chatRow={group.chatRow} />
          </Group>
        );
      })}
    </Stack>
  );
}

/// Chats, the ones used last; the others on demand.
function Rows({ chats, chatRow }: { chats: TeamsChat[]; chatRow: (chat: TeamsChat) => ReactNode }) {
  const { lang, t } = useI18n();
  const [all, setAll] = useState(false);
  const more = chats.length - FIRST;
  // One or two more are shown rather than a line that says so.
  const shown = all || more <= 2 ? chats : chats.slice(0, FIRST);
  return (
    <Stack gap={2}>
      {shown.map((chat) => chatRow(chat))}
      {shown.length < chats.length && (
        <Anchor component="button" type="button" size="xs" ta="left" className="tta-teams-more" onClick={() => setAll(true)}>
          {t("teams.more", { count: integer(lang, more) })}
        </Anchor>
      )}
    </Stack>
  );
}

type RowProps = {
  chat: TeamsChat;
  whole: boolean; // found by the filter: with its team's name
  out: boolean;
  disabled: boolean;
  onChoose: (choice: TeamsChoice, excluded: boolean) => void;
};

function ChatRow({ chat, whole, out, disabled, onChoose }: RowProps) {
  const { lang, t } = useI18n();
  const kind = t(KINDS.find((k) => k.kind === chat.kind)!.name);
  const own = chat.team && !whole ? chat.team.channel || t("teams.general") : chat.name;
  const day = new Date(chat.last).toLocaleDateString(locale(lang), { year: "numeric", month: "numeric", day: "numeric" });
  return (
    <label className="tta-teams-row">
      <Checkbox size="sm" checked={!out} disabled={disabled} onChange={() => onChoose({ level: chat.id, above: above(chat), below: [] }, !out)} />
      <span className="tta-teams-name" title={chat.name}>
        {own || kind}
      </span>
      <span className="tta-teams-note">{whole ? `${kind} · ${day}` : day}</span>
    </label>
  );
}
