#[cfg(target_os = "linux")]
mod linux {
    use std::fs;

    const IPV4_ROUTE_HEADER: &str =
        "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT";

    fn interface_names(proc_net_dev: &str) -> Result<Vec<String>, String> {
        let mut lines = proc_net_dev.lines();
        let first_header = lines
            .next()
            .ok_or_else(|| "/proc/net/dev is empty".to_string())?;
        let second_header = lines
            .next()
            .ok_or_else(|| "/proc/net/dev is missing its second header".to_string())?;
        if !first_header.starts_with("Inter-") || !second_header.trim_start().starts_with("face") {
            return Err("/proc/net/dev has an unexpected format".to_string());
        }

        let names: Vec<String> = lines
            .filter_map(|line| {
                line.split_once(':')
                    .map(|(name, _)| name.trim().to_string())
            })
            .collect();
        if names.is_empty() {
            return Err("network interface list is empty".to_string());
        }
        Ok(names)
    }

    fn validate_routes(ipv4_routes: &str, ipv6_routes: &str) -> Result<(), String> {
        let ipv4_lines: Vec<&str> = ipv4_routes.lines().collect();
        if !ipv4_lines.is_empty()
            && ipv4_lines[0].split_whitespace().collect::<Vec<_>>()
                != IPV4_ROUTE_HEADER.split_whitespace().collect::<Vec<_>>()
        {
            return Err("IPv4 route table has an unexpected format".to_string());
        }
        for line in ipv4_lines.iter().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 11 {
                return Err("IPv4 route table contains a malformed entry".to_string());
            }
            if fields[0] != "lo" {
                return Err(format!(
                    "IPv4 route uses a non-loopback interface: {}",
                    fields[0]
                ));
            }
        }

        for line in ipv6_routes.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 {
                return Err("IPv6 route table contains a malformed entry".to_string());
            }
            if fields[9] != "lo" {
                return Err(format!(
                    "IPv6 route uses a non-loopback interface: {}",
                    fields[9]
                ));
            }
        }
        Ok(())
    }

    pub fn require_isolated_network() -> Result<(), String> {
        let proc_net_dev = fs::read_to_string("/proc/net/dev")
            .map_err(|error| format!("cannot inspect network interfaces: {error}"))?;
        let mut interfaces = interface_names(&proc_net_dev)?;
        interfaces.sort();
        if interfaces.len() != 1 || interfaces[0] != "lo" {
            return Err(format!(
                "expected only the loopback interface, found {interfaces:?}"
            ));
        }

        let ipv4_routes = fs::read_to_string("/proc/net/route")
            .map_err(|error| format!("cannot inspect IPv4 routes: {error}"))?;
        let ipv6_routes = fs::read_to_string("/proc/net/ipv6_route")
            .map_err(|error| format!("cannot inspect IPv6 routes: {error}"))?;
        validate_routes(&ipv4_routes, &ipv6_routes)
    }

    #[cfg(test)]
    mod tests {
        use super::{interface_names, validate_routes};

        const PROC_NET_DEV_HEADER: &str =
            "Inter-| Receive | Transmit\n face |bytes packets|bytes packets\n";
        const IPV4_ROUTE_HEADER: &str =
            "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n";

        #[test]
        fn loopback_only_interface_table_parses() {
            let contents =
                format!("{PROC_NET_DEV_HEADER}    lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n");
            assert_eq!(interface_names(&contents).unwrap(), vec!["lo".to_string()]);
        }

        #[test]
        fn additional_interface_is_visible_to_the_gate() {
            let contents =
                format!("{PROC_NET_DEV_HEADER}    eth0: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n");
            assert_eq!(
                interface_names(&contents).unwrap(),
                vec!["eth0".to_string()]
            );
        }

        #[test]
        fn empty_route_tables_are_valid_but_non_loopback_routes_are_not() {
            assert!(validate_routes("", "").is_ok());
            let ipv4 =
                format!("{IPV4_ROUTE_HEADER}eth0 00000000 0100000A 0003 0 0 100 00000000 0 0 0\n");
            assert!(validate_routes(&ipv4, "").is_err());
            let ipv6 = format!(
                "20010db8000000000000000000000000 40 {} 00 {} 00000000 00 00000000 00000000 eth0\n",
                "0".repeat(32),
                "0".repeat(32)
            );
            assert!(validate_routes("", &ipv6).is_err());
        }
    }
}

pub fn require_isolated_network() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::require_isolated_network()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("the runtime network boundary is only qualified on Linux".to_string())
    }
}
