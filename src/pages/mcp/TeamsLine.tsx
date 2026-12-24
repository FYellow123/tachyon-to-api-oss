import { useState } from "react";
import { Anchor, Text } from "@mantine/core";
import type { Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { integer } from "../../format";
import { useI18n } from "../../i18n";
import { TeamsChats } from "./TeamsChats";

/// The Teams messages' line under the diagram, at the left edge under their box: how many chats are left out, and
/// the way to the list of them. Only there while Teams is searched (not while macOS refuses its data: KnowledgeTile says that).
export function TeamsLine({ status, onStatus }: { status: Status; onStatus: (status: Status) => void }) {
  const { lang, t } = useI18n();
  const [open, setOpen] = useState(false);
  const { enabled, found, blocked, chats, excluded } = status.knowledge.teams;
  const count = { count: integer(lang, chats ?? 0), excluded: integer(lang, excluded) };
  return (
    <>
      <Reveal show={enabled && found && !blocked}>
        <Text size="xs" c="dimmed" className="tta-teams-line">
          {chats === null ? t("teams.line.reading") : t(excluded > 0 ? "teams.line.some" : "teams.line.all", count)}
          {" · "}
          <Anchor component="button" type="button" inherit onClick={() => setOpen(true)}>
            {t("teams.line.choose")}
          </Anchor>
        </Text>
      </Reveal>
      <TeamsChats opened={open} onClose={() => setOpen(false)} onStatus={onStatus} />
    </>
  );
}
