<?php

namespace App\Reports;

class Outbox
{
    // Reached through Mailer::__call; nothing names it with a certain receiver.
    public function forwarded()
    {
    }
}
