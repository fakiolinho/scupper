<?php

namespace App\Services;

class Billing
{
    public const RATE = 1;

    public function charge()
    {
        return self::RATE;
    }

    public function refund()
    {
    }

    private function unusedPrivate()
    {
    }
}
