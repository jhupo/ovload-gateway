ALTER TABLE outbound_proxies ADD COLUMN ip_family text NOT NULL DEFAULT 'auto'
    CHECK (ip_family IN ('auto', 'ipv4_only', 'ipv6_only'));
