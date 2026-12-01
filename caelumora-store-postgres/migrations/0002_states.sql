-- The states (issues 04, 657), each by its kind, its channel and its holder - '' for the state of
-- the channel itself -: its document, as serde writes it, without its parts; the chains of each a
-- row per node, in the order the nodes were added (`seq`), each with the message it is about, and
-- their heads with what is folded of them; the items folded of a chain, each as it stands, found
-- by the message it is about; and the values kept by digest beside a state, each once by its part
-- and digest. Ids and digests are kept as text, as they are written (`Display`).

-- A state's document, and whether it has work under way (issue 388): what a restart starts
-- again, read from the partial index.
CREATE TABLE states (
    kind text NOT NULL,
    channel_id text NOT NULL,
    holder text NOT NULL,
    has_work_under_way boolean NOT NULL,
    body jsonb NOT NULL,
    PRIMARY KEY (kind, channel_id, holder)
);
CREATE INDEX states_channel ON states (channel_id);
CREATE INDEX states_holder ON states (holder);
CREATE INDEX states_under_way ON states (kind, channel_id) WHERE has_work_under_way;

-- A chain of a state: its head, and what is folded of it as it is written - its document and up
-- to where it is folded (`FoldedDocument`).
CREATE TABLE state_chains (
    kind text NOT NULL,
    channel_id text NOT NULL,
    holder text NOT NULL,
    part text NOT NULL,
    head jsonb,
    folded jsonb,
    folded_end bigint,
    PRIMARY KEY (kind, channel_id, holder, part)
);
CREATE INDEX state_chains_channel ON state_chains (channel_id);
CREATE INDEX state_chains_holder ON state_chains (holder);

CREATE TABLE state_chain_nodes (
    kind text NOT NULL,
    channel_id text NOT NULL,
    holder text NOT NULL,
    part text NOT NULL,
    seq bigint NOT NULL,
    about text,
    node jsonb NOT NULL,
    PRIMARY KEY (kind, channel_id, holder, part, seq)
);
CREATE INDEX state_chain_nodes_channel ON state_chain_nodes (channel_id);
CREATE INDEX state_chain_nodes_holder ON state_chain_nodes (holder);
CREATE INDEX state_chain_nodes_about ON state_chain_nodes (kind, channel_id, holder, part, about) WHERE about IS NOT NULL;

CREATE TABLE state_folded_items (
    kind text NOT NULL,
    channel_id text NOT NULL,
    holder text NOT NULL,
    part text NOT NULL,
    seq bigint NOT NULL,
    about text,
    item jsonb NOT NULL,
    PRIMARY KEY (kind, channel_id, holder, part, seq)
);
CREATE INDEX state_folded_items_channel ON state_folded_items (channel_id);
CREATE INDEX state_folded_items_holder ON state_folded_items (holder);
CREATE INDEX state_folded_items_about ON state_folded_items (kind, channel_id, holder, part, about) WHERE about IS NOT NULL;

CREATE TABLE state_kept_values (
    kind text NOT NULL,
    channel_id text NOT NULL,
    holder text NOT NULL,
    part text NOT NULL,
    digest text NOT NULL,
    value jsonb NOT NULL,
    PRIMARY KEY (kind, channel_id, holder, part, digest)
);
CREATE INDEX state_kept_values_channel ON state_kept_values (channel_id);
CREATE INDEX state_kept_values_holder ON state_kept_values (holder);
