<?php

namespace App\Reports;

// E5: member accesses whose receiver's class is certain only reach that class's hierarchy.
class Reports
{
    public function __construct(private Mailer $mailer)
    {
    }

    public function run(Exporter $exporter, Mailer $other)
    {
        $this->mailer->send();        // typed property: Mailer::send, and QueuedMailer::send (an override)
        $exporter->export();          // typed parameter, an interface: CsvExporter::export
        $this->archive();             // $this: Reports::archive only, not Mailer::archive
        $this->mailer->forwarded();   // Mailer doesn't declare it (`__call`): any `forwarded` stays alive
        $other = $this->pick();       // reassigned: no longer certain, so by name
        $other->resend();
        $flush = function () {
            return $this->flush();    // inside a closure `$this` can be rebound: by name
        };
        (new QueuedMailer())->ping();

        return $flush;
    }

    private function archive()
    {
    }

    private function pick()
    {
        return null;
    }
}
