// The proxy's address in the settings: one "http://host:port" field for [server] host and port
// (2026-11-06; the port had a field of its own before).

import type { MessageKey } from "../../i18n";

export type ParsedAddress = { host: string; port: number } | { error: MessageKey };

/// Ports below 1024 belong to system services; probing one got the app ended by the company's
/// security software (server::FIRST_USER_PORT).
const FIRST_PORT = 1024;

const IPV4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;
const HOST_NAME = /^(?=.{1,253}$)[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)*$/i;

/// "http://127.0.0.1:8787" -> host and port; "http://" may be left out, a trailing "/" too.
/// IPv6 is refused: the address handed to the clients would need brackets (routing::proxy_url).
export function parseAddress(text: string): ParsedAddress {
  let rest = text.trim();
  if (/^https:\/\//i.test(rest)) return { error: "settings.address.https" };
  rest = rest.replace(/^http:\/\//i, "");
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(rest) || rest === "") return { error: "settings.address.format" };
  rest = rest.replace(/\/$/, "");
  if (/[/?#@\s]/.test(rest)) return { error: "settings.address.path" };
  if (rest.startsWith("[") || (rest.match(/:/g) ?? []).length > 1) return { error: "settings.address.ipv6" };
  const colon = rest.indexOf(":");
  if (colon < 0) return { error: "settings.address.no_port" };
  const host = rest.slice(0, colon).toLowerCase();
  const digits = rest.slice(colon + 1);
  const port = /^\d{1,5}$/.test(digits) ? Number(digits) : NaN;
  if (!(port >= FIRST_PORT && port <= 65535)) return { error: "settings.address.port" };
  const ipv4 = IPV4.exec(host);
  const hostValid = ipv4 ? ipv4.slice(1).every((octet) => Number(octet) <= 255) : HOST_NAME.test(host);
  if (!hostValid) return { error: "settings.address.host" };
  return { host, port };
}

export function formatAddress(host: string, port: number): string {
  return `http://${host}:${port}`;
}

/// Only this computer can connect to it.
export function isLoopback(host: string): boolean {
  return host === "localhost" || host.startsWith("127.");
}
