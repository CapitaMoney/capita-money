<?php
// SPDX-License-Identifier: AGPL-3.0-only
// Removing the plugin removes the one thing it kept: the link.
if (!defined('WP_UNINSTALL_PLUGIN')) {
    exit;
}
delete_option('kudos_button_link');
