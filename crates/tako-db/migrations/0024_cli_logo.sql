-- An agent CLI can have a logo of your own: the name of an image the app keeps in its logos
-- folder. NULL shows the icon Tako draws for that CLI.
ALTER TABLE cli_adapter ADD COLUMN logo TEXT;
