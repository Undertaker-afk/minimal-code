#!/usr/bin/env bash
# Pseudo-agent: changes nothing. Every prompt must FAIL (proves the checks are not trivially green).
if [[ "${1:-}" == "--version" ]]; then echo noop; fi
exit 0
