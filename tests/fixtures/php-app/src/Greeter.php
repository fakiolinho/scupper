<?php

namespace App;

class Greeter
{
    private string $unusedProperty = 'x';

    public function greet(string $name): string
    {
        return "hello {$name}";
    }

    // Nothing calls this: dead.
    public function farewell(string $name): string
    {
        return "bye {$name}";
    }
}
