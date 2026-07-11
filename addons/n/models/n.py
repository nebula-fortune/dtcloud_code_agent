# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class n(models.Model):
    _name = 'n'
    _description = 'n'

    name = fields.Char(string='Name', required=True)
