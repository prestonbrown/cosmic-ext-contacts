#!/bin/sh
# Stands in for Online Accounts in tests: says that it ran, beside the name it was started by.
echo started > "${0%/*}/started"
