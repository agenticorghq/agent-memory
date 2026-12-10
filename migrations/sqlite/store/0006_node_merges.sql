-- P2 C6b (round 41): entity merges. A merged node keeps its row, names and edges; reads follow
-- `merged_into` to the surviving node and gather the nodes merged into it, through this index.
CREATE INDEX nodes_merged ON nodes(merged_into) WHERE merged_into IS NOT NULL;
