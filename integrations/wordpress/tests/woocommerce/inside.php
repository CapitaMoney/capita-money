<?php
// SPDX-License-Identifier: AGPL-3.0-only
// Runs inside the test shop: mails go into a file instead of out.
add_filter('pre_wp_mail', function ($no, $mail) {
    file_put_contents('/shared/mails.jsonl', json_encode(array(
        'to' => $mail['to'], 'subject' => $mail['subject'], 'text' => $mail['message'],
    )) . "\n", FILE_APPEND | LOCK_EX);
    return true;
}, 10, 2);
