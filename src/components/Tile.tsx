import type { ReactNode } from "react";
import { Card, Group, Title, type CardProps } from "@mantine/core";

type Props = CardProps & {
  title?: ReactNode; // the title row, at the top
  extra?: ReactNode; // on the right of the title row (a badge, a hint)
  className?: string;
  children?: ReactNode;
};

/// A glass tile (glass.css). Below the title row, the content is centered vertically, so tiles
/// that share a grid row (and so its height) look balanced.
export function Tile({ title, extra, className, children, ...props }: Props) {
  const classes = ["tta-tile", className ?? ""].filter(Boolean).join(" ");
  return (
    <Card className={classes} {...props}>
      {title !== undefined && (
        <Group justify="space-between" wrap="nowrap" mb="sm" gap="sm" mih={24}>
          <Title order={5} style={{ minWidth: 0 }}>
            {title}
          </Title>
          {extra}
        </Group>
      )}
      <div className="tta-tile-body">{children}</div>
    </Card>
  );
}
