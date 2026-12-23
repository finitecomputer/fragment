export default async (h) => {
  const a = await h.person("ann@e2e.test");
  const name = "hand--ab2c";
  await h.tell("create", "POST", "/api/fragments", { key: a, body: { name } });
  for (const p of ["status", "manifest", "members", "channels", "files", "events", "comments", "subscriptions", "invites", "secrets", "triggers", "runs", "schedules", "address", "door"]) await h.tell(p, "GET", `/api/f/${name}/${p}`, { key: a });
  await h.rows("rows", name);
};
