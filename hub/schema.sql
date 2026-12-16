CREATE TABLE IF NOT EXISTS principal(
 digest text PRIMARY KEY,
 space text NOT NULL,
 actor text NOT NULL,
 role text NOT NULL CHECK(role IN ('admin','agent','gateway','invite')),
 gateway text, expires timestamptz,
 UNIQUE(space,actor)
);
CREATE TABLE IF NOT EXISTS gateways(
 space text NOT NULL,
 id text NOT NULL,
 label text NOT NULL,
 seen timestamptz,
 epoch text,
 PRIMARY KEY(space,id)
);
CREATE TABLE IF NOT EXISTS devices(
 space text NOT NULL,
 gateway text NOT NULL,
 id text NOT NULL,
 label text NOT NULL,
 online boolean NOT NULL,
 shared boolean NOT NULL DEFAULT false,
 present boolean NOT NULL DEFAULT true,
 PRIMARY KEY(space,id),
 FOREIGN KEY(space,gateway) REFERENCES gateways(space,id)
);
CREATE TABLE IF NOT EXISTS grants(
 space text NOT NULL,
 actor text NOT NULL,
 device text NOT NULL,
 expires timestamptz NOT NULL,
 PRIMARY KEY(space,actor,device),
 FOREIGN KEY(space,actor) REFERENCES principal(space,actor),
 FOREIGN KEY(space,device) REFERENCES devices(space,id)
);
CREATE TABLE IF NOT EXISTS events(
 seq bigserial PRIMARY KEY,
 space text NOT NULL, actor text NOT NULL, action text NOT NULL, target text NOT NULL,
 created timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS operations(
 space text NOT NULL, actor text NOT NULL,id text NOT NULL, device text NOT NULL,action text NOT NULL,status text NOT NULL,
 PRIMARY KEY(space,actor,id)
);
CREATE TABLE IF NOT EXISTS leases(
 space text NOT NULL,device text NOT NULL,actor text NOT NULL,until_ts timestamptz NOT NULL,
 PRIMARY KEY(space,device)
);
UPDATE operations SET status='unknown' WHERE status='pending';
ALTER TABLE grants ADD COLUMN IF NOT EXISTS allow_draft boolean NOT NULL DEFAULT false;
ALTER TABLE operations ADD COLUMN IF NOT EXISTS payload_hash text NOT NULL DEFAULT '';
