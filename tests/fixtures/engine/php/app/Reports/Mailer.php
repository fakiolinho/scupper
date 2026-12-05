<?php

namespace App\Reports;

class Mailer
{
    public function send()
    {
    }

    // Only `$this->archive()` in Reports calls a method of this name: dead.
    public function archive()
    {
    }

    public function resend()
    {
    }

    public function flush()
    {
    }

    public function __call($name, $arguments)
    {
        return (new Outbox())->$name(...$arguments);
    }
}
