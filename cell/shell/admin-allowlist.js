// Sign-in allowlist view helpers for `/admin#access` (admin.js).

/** Format the banner summary describing whether this deployment restricts
 * sign-in to an allowlist and how many addresses are allowed. */
export function allowlistModeText(view) {
  const configured = view?.configured?.length ?? 0;
  const added = view?.added?.length ?? 0;
  if (!view?.restricted) {
    return added > 0
      ? `Open sign-in (no deploy allowlist configured; ${added} saved guest ${added === 1 ? "entry" : "entries"} inactive until allowed_emails is set).`
      : "Open sign-in (no deploy allowlist configured; anyone with a verified email can sign in).";
  }
  return `Restricted sign-in: ${configured} from deploy config, ${added} operator-added ${added === 1 ? "guest" : "guests"}.`;
}

/** Combine operator-added guest rows (removable, newest first) and read-only
 * deploy-config emails into a single display list. If an email appears in both,
 * both sources remain visible so an operator can remove the redundant guest row. */
export function allowlistRows(view) {
  const rows = [];
  for (const entry of view?.added ?? []) {
    rows.push({
      email: entry.email,
      source: "operator",
      addedAt: entry.addedAt,
      addedBy: entry.addedBy,
      note: entry.note || "",
      removable: true,
    });
  }
  for (const email of view?.configured ?? []) {
    rows.push({
      email,
      source: "config",
      addedAt: null,
      addedBy: "",
      note: "Default team list (deploy config)",
      removable: false,
    });
  }
  return rows;
}
